ENV["RAILS_ENV"] = "test"
require "rails"
require "action_controller/railtie"
require "active_record/railtie"
require "rack/mock"
require_relative "../../migration"
require_relative "../../../../target/iron-package/iron_total"
require_relative "../shop/app/services/positive_total"

class ReceiptApp < Rails::Application
  config.root = __dir__
  config.load_defaults 8.1
  config.eager_load = false
  config.api_only = true
  config.hosts.clear
  config.secret_key_base = "b" * 64
  config.logger = Logger.new(nil)
  config.cache_store = :memory_store
  config.action_dispatch.show_exceptions = :none
end

ReceiptApp.initialize!
ActiveRecord::Schema.verbose = false
ActiveRecord::Schema.define do
  create_table(:orders) { |t| t.integer :total, null: false }
end
baseline = lambda do |xs|
  raise ArgumentError, "invalid" unless xs.is_a?(Array) && xs.size <= 1024 && xs.all? { |x| x.is_a?(Integer) && (-2**31...2**31).cover?(x) }
  total = positive_total(xs)
  raise RangeError, "overflow" if total > 2147483647
  total
end
ROUTES = Migration.new("create" => baseline)
client = Rack::MockRequest.new(Rails.application)
writes = 0
ActiveSupport::Notifications.subscribe("sql.active_record") do |*, payload|
  writes += 1 if payload[:sql].match?(/\A(?:INSERT|DELETE|UPDATE)/i)
end
post = lambda do |xs, status|
  before = writes
  response = client.post("/orders", "CONTENT_TYPE" => "application/json", input: JSON.generate({items: xs}))
  raise response.body unless response.status == status
  body = JSON.parse(response.body)
  if status == 201
    raise unless writes == before + 1 && body["total"] == 7
    raise unless Rails.cache.read("receipt:#{body['id']}") == 7
    raise unless JSON.parse(client.get("/orders/#{body['id']}").body) == {"total" => 7}
  else
    raise unless writes == before && body["error"] == "overflow"
  end
end
cases = [[2, -3, 5], [2147483647, 1]]
post.call(cases.first, 201)
post.call(cases.last, 422)
raise if ROUTES.observe("create", ->(xs) { 0 }, cases)
raise unless ROUTES.observe("create", IronTotal.method(:solve), cases)
raise unless writes == 1
ROUTES.promote("create")
post.call(cases.first, 201)
post.call(cases.last, 422)
ROUTES.rollback("create")
post.call(cases.first, 201)
raise unless writes == 3 && Order.count == 3
puts JSON.generate({posts: 5, inserts: writes, reads: 3, ledger: ROUTES.ledger})
