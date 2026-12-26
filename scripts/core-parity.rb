# frozen_string_literal: true

# Core Ruby/Python behavior parity harness (Ruby side).
#
# Loads a printed Iron core view (classes, constants, validate and controller
# methods), serves the JSON core API on 127.0.0.1 and lets
# `iron core verify --base http://127.0.0.1:PORT` replay the behavior script.
#
# Usage: ruby scripts/core-parity.rb <view.rb> <port> <revision>

require "json"
require "socket"

view_path, port_text, revision = ARGV
abort "usage: ruby core-parity.rb <view.rb> <port> <revision>" unless view_path && port_text
port = Integer(port_text)
revision ||= "000000000000"
load File.expand_path(view_path)

class QueryError < StandardError; end

def percent_decode(text)
  text.gsub("+", " ").gsub(/%([0-9A-Fa-f]{2})/) { [$1].pack("H2") }
end

def type_name(symbol)
  symbol.to_s
end

def load_units
  units = {}
  Object.constants.map(&:to_s).select { |name| name.start_with?("RESOURCE_") }.each do |const_name|
    info = Object.const_get(const_name)
    controller_class = Object.const_get(info[:controller])
    model_class = controller_class::MODEL
    fields = model_class::FIELDS.map { |name, type| [name.to_s, type] }
    unit = {
      segment: info[:segment],
      controller_name: info[:controller],
      controller: controller_class.new,
      model_class: model_class,
      model_name: model_class.name,
      fields: fields,
      filters: model_class.const_defined?(:FILTERS) ? model_class::FILTERS.map(&:to_s) : [],
      sorts: model_class.const_defined?(:SORTS) ? model_class::SORTS.map(&:to_s) : [],
      has_many: model_class.const_defined?(:HAS_MANY) ? model_class::HAS_MANY.map(&:to_s) : [],
      belongs_to: model_class.const_defined?(:BELONGS_TO) ? model_class::BELONGS_TO : nil
    }
    units[unit[:segment]] = unit
  end
  units
end

UNITS = load_units

def field_type(unit, name)
  pair = unit[:fields].find { |field, _| field == name }
  pair ? pair[1] : nil
end

def error(status, message)
  { status: status, error: message }
end

def records_of(unit)
  unit[:controller].instance_variable_get(:@records)
end

def snapshot(unit)
  controller = unit[:controller]
  [controller.instance_variable_get(:@records).map(&:dup), controller.instance_variable_get(:@next_id)]
end

def restore(unit, saved)
  controller = unit[:controller]
  controller.instance_variable_set(:@records, saved[0])
  controller.instance_variable_set(:@next_id, saved[1])
end

def record_json(unit, record)
  out = {}
  unit[:fields].each { |name, _| out[name] = record.public_send(name) }
  out
end

def build_record(unit, body)
  return [nil, "body must be a JSON object"] unless body.is_a?(Hash)
  return [nil, "do not supply `id`; the store assigns it"] if body.key?("id")
  allowed = unit[:fields].map(&:first)
  body.each_key do |key|
    return [nil, "unknown field `#{key}`"] unless allowed.include?(key)
  end
  record = unit[:model_class].new
  unit[:fields].each do |name, type|
    next if name == "id"
    unless body.key?(name)
      return [nil, "missing field `#{name}`"]
    end
    value = body[name]
    case type
    when :integer
      return [nil, "field `#{name}` needs an integer value"] unless value.is_a?(Integer)
    when :string
      return [nil, "field `#{name}` needs a string value"] unless value.is_a?(String)
    when :boolean
      return [nil, "field `#{name}` needs a boolean value"] unless value == true || value == false
    end
    record.public_send("#{name}=", value)
  end
  [record, nil]
end

def parent_unit(unit)
  relation = unit[:belongs_to]
  return nil unless relation
  UNITS.values.find { |candidate| candidate[:model_name] == relation[:model] }
end

def parent_exists?(unit, record)
  relation = unit[:belongs_to]
  return true unless relation
  parent = parent_unit(unit)
  return false unless parent
  fk = record.public_send(relation[:field])
  records_of(parent).any? { |item| item.id == fk }
end

def create_record(unit, body, override_field, override_value)
  record, problem = build_record(unit, body)
  return error(400, "invalid body: #{problem}") if problem
  record.public_send("#{override_field}=", override_value) if override_field
  saved = snapshot(unit)
  response = unit[:controller].create(record)
  if response[:status] == 201 && !parent_exists?(unit, response[:body])
    restore(unit, saved)
    return error(422, "#{unit[:belongs_to][:model]} must exist")
  end
  restore(unit, saved) unless response[:status] == 201
  response
end

def update_record(unit, id, body, override_field, override_value)
  record, problem = build_record(unit, body)
  return error(400, "invalid body: #{problem}") if problem
  record.public_send("#{override_field}=", override_value) if override_field
  saved = snapshot(unit)
  response = unit[:controller].update(id, record)
  if response[:status] == 200 && !parent_exists?(unit, response[:body])
    restore(unit, saved)
    return error(422, "#{unit[:belongs_to][:model]} must exist")
  end
  response
end

def destroy_record(unit, id)
  saved = snapshot(unit)
  response = unit[:controller].destroy(id)
  unless response[:status] == 204
    restore(unit, saved)
    return response
  end
  restore(unit, saved)
  unit[:has_many].each do |child_name|
    child = UNITS.values.find { |candidate| candidate[:model_name] == child_name }
    next unless child && child[:belongs_to]
    relation = child[:belongs_to]
    next if relation[:on_delete] != :restrict
    referenced = records_of(child).any? { |item| item.public_send(relation[:field]) == id }
    if referenced
      return error(409, "Cannot delete #{unit[:model_name]} while #{child_name} records reference it")
    end
  end
  unit[:has_many].each do |child_name|
    child = UNITS.values.find { |candidate| candidate[:model_name] == child_name }
    next unless child && child[:belongs_to]
    relation = child[:belongs_to]
    next if relation[:on_delete] != :cascade
    records_of(child).reject! { |item| item.public_send(relation[:field]) == id }
  end
  records_of(unit).reject! { |item| item.id == id }
  { status: 204 }
end

def parse_query(unit, query)
  limit = 100
  offset = 0
  filters = []
  sort_field = nil
  descending = false
  seen_order = false
  seen = []
  unless query.empty?
    query.split("&").each do |part|
      key, raw = part.split("=", 2)
      raise QueryError, "`#{part}` is not a key=value pair" if raw.nil?
      key = percent_decode(key)
      raw = percent_decode(raw)
      raise QueryError, "duplicate `#{key}` parameter" if seen.include?(key)
      seen << key
      case key
      when "limit"
        unless raw.match?(/\A\d+\z/) && (1..100).cover?(raw.to_i)
          raise QueryError, "`limit` must be an integer from 1 to 100"
        end
        limit = raw.to_i
      when "offset"
        unless raw.match?(/\A\d+\z/)
          raise QueryError, "`offset` must be a non-negative integer"
        end
        offset = raw.to_i
      when "sort"
        unless unit[:sorts].include?(raw)
          allowed = if unit[:sorts].empty?
                      "sort is not supported"
                    else
                      "`sort` must be one of: #{unit[:sorts].join(", ")}"
                    end
          raise QueryError, allowed
        end
        sort_field = raw
      when "order"
        seen_order = true
        case raw
        when "asc" then descending = false
        when "desc" then descending = true
        else raise QueryError, "`order` must be asc or desc"
        end
      else
        unless unit[:filters].include?(key)
          raise QueryError, "unknown filter `#{key}`"
        end
        case field_type(unit, key)
        when :string
          filters << [key, raw]
        when :integer
          unless raw.match?(/\A-?\d+\z/)
            raise QueryError, "filter `#{key}` needs a integer value"
          end
          filters << [key, raw.to_i]
        when :boolean
          case raw
          when "true" then filters << [key, true]
          when "false" then filters << [key, false]
          else raise QueryError, "filter `#{key}` needs a boolean value"
          end
        else
          raise QueryError, "unknown filter `#{key}`"
        end
      end
    end
  end
  raise QueryError, "`order` needs `sort`" if seen_order && sort_field.nil?
  [limit, offset, filters, sort_field, descending]
end

def compare_values(left, right)
  left = left ? 1 : 0 if left == true || left == false
  right = right ? 1 : 0 if right == true || right == false
  left <=> right
end

def index_records(unit, query, extra_filters)
  begin
    limit, offset, filters, sort_field, descending = parse_query(unit, query)
  rescue QueryError => problem
    return error(400, "invalid query: #{problem.message}")
  end
  extra_filters.each { |pair| filters << pair }
  records = unit[:controller].index(1_000_000, 0)[:body]
  records = records.select do |record|
    filters.all? { |name, value| record.public_send(name) == value }
  end
  if sort_field
    records = records.sort do |left, right|
      order = compare_values(left.public_send(sort_field), right.public_send(sort_field))
      order = -order if descending
      order.zero? ? (left.id <=> right.id) : order
    end
  else
    records = records.sort_by(&:id)
  end
  { status: 200, body: records.drop(offset).first(limit) }
end

def parse_id(raw)
  return nil unless raw && raw.match?(/\A-?\d+\z/)
  raw.to_i
end

def route(method, path, body)
  question = path.index("?")
  raw_path = question ? path[0...question] : path
  query = question ? path[(question + 1)..] : ""
  parts = raw_path.split("/").reject(&:empty?).map { |part| percent_decode(part) }
  return error(404, "not found") if parts.empty?

  nested = parts.length >= 3 && parts.length <= 4 && UNITS.key?(parts[0]) && UNITS.key?(parts[2])
  if nested
    parent_segment = parts[0]
    parent_id_raw = parts[1]
    unit = UNITS[parts[2]]
    member_id_raw = parts[3]
  else
    parent_segment = nil
    parent_id_raw = nil
    unit = UNITS[parts[0]]
    member_id_raw = parts[1]
  end
  return error(404, "resource not found") unless unit

  parent_relation = unit[:belongs_to]
  override_field = nil
  override_value = nil
  extra_filters = []
  if nested && parent_relation
    parent_id = parse_id(parent_id_raw)
    unless parent_id
      return error(400, "invalid query: `#{parent_relation[:field]}` must be an integer")
    end
    override_field = parent_relation[:field]
    override_value = parent_id
    extra_filters << [parent_relation[:field], parent_id]
  end

  if member_id_raw.nil? || member_id_raw == "new"
    case method
    when "GET"
      index_records(unit, query, extra_filters)
    when "POST"
      parsed = body.to_s.empty? ? {} : JSON.parse(body)
      create_record(unit, parsed, override_field, override_value)
    else
      error(404, "not found")
    end
  elsif parts.last == "edit"
    error(404, "not found")
  else
    id = parse_id(member_id_raw)
    unless id
      return error(400, "invalid id")
    end
    case method
    when "GET"
      unit[:controller].show(id)
    when "PATCH", "PUT"
      parsed = body.to_s.empty? ? {} : JSON.parse(body)
      update_record(unit, id, parsed, override_field, override_value)
    when "DELETE"
      destroy_record(unit, id)
    else
      error(404, "not found")
    end
  end
end

def http_response(status, body, revision)
  payload = body.nil? ? "" : JSON.generate(body)
  reason = {
    200 => "OK", 201 => "Created", 204 => "No Content", 400 => "Bad Request",
    404 => "Not Found", 405 => "Method Not Allowed", 409 => "Conflict",
    422 => "Unprocessable Entity", 423 => "Locked", 500 => "Internal Server Error"
  }[status] || "Status"
  "HTTP/1.1 #{status} #{reason}\r\n" \
    "Content-Type: application/json\r\n" \
    "Content-Length: #{payload.bytesize}\r\n" \
    "x-iron-core-revision: #{revision}\r\n" \
    "Connection: close\r\n\r\n#{payload}"
end

def handle_request(method, target, body)
  parsed = route(method, target, body)
  if parsed[:error]
    [parsed[:status], { "error" => parsed[:error] }]
  elsif parsed[:status] == 204
    [204, nil]
  else
    record = parsed[:body]
    if record.is_a?(Array)
      parts = target.split("?").first.split("/").reject(&:empty?)
      segment = parts.length >= 3 && UNITS.key?(parts[2]) ? parts[2] : parts[0]
      unit = UNITS[segment]
      [200, record.map { |item| record_json(unit, item) }]
    else
      unit = UNITS.values.find { |candidate| candidate[:model_class] == record.class }
      [parsed[:status], record_json(unit, record)]
    end
  end
end

server = TCPServer.new("127.0.0.1", port)
loop do
  client = server.accept
  begin
    request_line = client.gets("\r\n")
    next if request_line.nil? || request_line.strip.empty?
    method, target, = request_line.strip.split(" ", 3)
    next unless method && target
    headers = {}
    while (line = client.gets("\r\n"))
      break if line == "\r\n" || line.empty?
      name, value = line.split(":", 2)
      headers[name.strip.downcase] = value.strip if name && value
    end
    length = headers["content-length"].to_i
    body = length.positive? ? client.read(length) : ""
    status, payload = handle_request(method, target, body)
    client.write(http_response(status, payload, revision))
  rescue StandardError => problem
    warn "core-parity.rb: #{problem.class}: #{problem.message}"
    warn problem.backtrace.first(5).join("\n") if problem.backtrace
    begin
      client.write(http_response(500, { "error" => "parity harness: #{problem.message}" }, revision))
    rescue StandardError
      nil
    end
  ensure
    begin
      client.close
    rescue StandardError
      nil
    end
  end
end
