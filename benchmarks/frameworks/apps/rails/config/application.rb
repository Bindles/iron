# frozen_string_literal: true

require "rails"
require "action_controller/railtie"
require "active_record/railtie"
require "sqlite3"

module FixtureRails
  class Application < Rails::Application
    config.load_defaults 8.1
    config.eager_load = false
    config.enable_reloading = false
    config.secret_key_base = ENV.fetch(
      "SECRET_KEY_BASE",
      "rail-fixture-scoreboard-secret-key-base-000000000000000000000000000000"
    )
    config.session_store :cookie_store, key: "_fixture_session", same_site: :lax
    config.hosts.clear
    config.force_ssl = false
    config.action_controller.allow_forgery_protection = true
    config.log_level = :warn
    config.logger = Logger.new(IO::NULL)
  end
end
