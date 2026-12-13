ENV["RAILS_ENV"] = "test"
require "rails"
require "action_controller/railtie"
require "active_record/railtie"
require "action_view/railtie" unless ARGV.first == "api"
require "rack/mock"
require "json"
require "tmpdir"
require_relative "../../migration"
require_relative "../../../../target/iron-package/iron_total"
require_relative "../shop/app/services/positive_total"
API_MODE = ARGV.first == "api"

class LocalShop < Rails::Application
  config.root = __dir__
  config.load_defaults 8.1
  config.eager_load = false
  config.api_only = API_MODE
  config.hosts.clear
  config.secret_key_base = "a" * 64
  config.logger = Logger.new(nil)
  config.cache_store = :memory_store
  config.consider_all_requests_local = true
  config.action_dispatch.show_exceptions = :none
end

module Trace
  def self.start
    @spans = []
  end

  def self.event(label)
    loc = caller_locations.find { |frame| frame.path.tr("\\", "/").include?("/fixtures/rails/app/") }
    return unless loc
    @spans << {label:, file: loc.path.tr("\\", "/").split("/fixtures/rails/").last, line: loc.lineno}
  end

  def self.spans
    @spans.dup
  end
end

LocalShop.initialize!
ActiveRecord::Schema.verbose = false
ActiveRecord::Schema.define do
  create_table :contributions do |t|
    t.string :batch
    t.integer :amount
  end
end
raise "autoload failed" unless Object.autoload?(:Contribution) && Object.autoload?(:TotalsController)
[2, -3, 5].each { |x| Contribution.create!(batch: "sample", amount: x) }
[2147483647, 1].each { |x| Contribution.create!(batch: "large", amount: x) }

ruby_total = lambda do |xs|
  raise ArgumentError, "invalid" unless xs.is_a?(Array) && xs.length <= 1024 && xs.all? { |x| x.is_a?(Integer) && (-2**31...2**31).cover?(x) }
  value = positive_total(xs)
  raise RangeError, "overflow" unless (-2**31...2**31).cover?(value)
  value
end
MIGRATION = Migration.new("/total" => ruby_total, "/preview" => ruby_total)
native = IronTotal.method(:solve)
writes = 0
ActiveSupport::Notifications.subscribe("sql.active_record") do |*, payload|
  Trace.event("SQL") if payload[:sql].include?("contributions")
  writes += 1 if payload[:sql].match?(/\A(?:INSERT|DELETE|UPDATE)/i)
end
ActiveSupport::Notifications.subscribe("cache_write.active_support") do |*|
  Trace.event("cache")
  writes += 1
end
client = Rack::MockRequest.new(Rails.application)
observations = []
request = lambda do |route, batch, status, want|
  Trace.start
  before = writes
  response = client.get("#{route}?batch=#{batch}&unused=private", "HTTP_COOKIE" => "private")
  raise response.body unless response.status == status && response.body.strip == want
  raise "duplicate execution" unless writes == before + 1
  spans = Trace.spans
  raise spans.inspect unless spans.map { |s| s[:label] } == %w[callback model SQL cache handler]
  # Record only an allowlisted route and integer payload. No headers or URL.
  observations << {route:, values: Rails.cache.read("contributions:#{batch}"), status:, spans:}
end
ok = API_MODE ? '{"total":7}' : '<output>7</output>'
request.call("/total", "sample", 200, ok)
request.call("/total", "large", 422, '{"error":"overflow"}')
request.call("/preview", "sample", 200, '{"total":7}')
vectors = observations.take(2).map { |r| r.fetch(:values) } + [[], [true]]
before = writes
raise if MIGRATION.observe("/total", ->(xs) { 0 }, vectors)
begin
  MIGRATION.promote("/total")
  raise "mismatch promoted"
rescue KeyError
end
raise unless MIGRATION.observe("/total", native, vectors)
raise unless writes == before
MIGRATION.promote("/total")
raise unless MIGRATION.states["/preview"] == :ruby
request.call("/total", "sample", 200, ok)
request.call("/total", "large", 422, '{"error":"overflow"}')
MIGRATION.rollback("/total")
request.call("/total", "sample", 200, ok)
raise unless MIGRATION.observe("/preview", native, vectors)
MIGRATION.promote("/preview")
request.call("/preview", "sample", 200, '{"total":7}')
MIGRATION.rollback("/preview")
puts JSON.generate({rails: Rails.version, ruby: RUBY_VERSION, sqlite: SQLite3::VERSION,
  mode: ARGV.first, observations:, writes:, ledger: MIGRATION.ledger})
