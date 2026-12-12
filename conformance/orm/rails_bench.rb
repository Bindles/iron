# frozen_string_literal: true

# The ActiveRecord side of the ORM scorecard benchmark.
#
# Every scenario here has the same name, data shape and operation count as
# `crates/iron/examples/orm_bench.rs`. The scorer divides the two throughputs
# to get one speed ratio per scenario, so a scenario that changes here must
# change there too.
#
# Usage:
#   ruby conformance/orm/rails_bench.rb [--out PATH] [--quick]
#
# The output is JSON. Seed time is not measured; every scenario is warmed up
# once at a smaller size before the timed run.

require "active_record"
require "json"
require "sqlite3"
require "time"
require "tmpdir"

ROOT = File.expand_path("../..", __dir__)
OUT = File.join(__dir__, "rails.json")

options = { out: OUT, quick: false }
until ARGV.empty?
  case (flag = ARGV.shift)
  when "--out" then options[:out] = File.expand_path(ARGV.shift)
  when "--quick" then options[:quick] = true
  else abort "unknown argument: #{flag}"
  end
end

scale = options[:quick] ? 0.1 : 1.0
def n(base, scale) = [(base * scale).round, 1].max

db_path = File.join(Dir.tmpdir, "iron-orm-rails-#{Process.pid}.sqlite3")
File.delete(db_path) if File.exist?(db_path)

ActiveRecord::Base.logger = nil
ActiveRecord::Base.establish_connection(adapter: "sqlite3", database: db_path, pool: 5)
ActiveRecord::Base.connection.execute("PRAGMA journal_mode = WAL")

ActiveRecord::Schema.verbose = false
ActiveRecord::Schema.define do
  create_table :authors, force: true do |t|
    t.string :name, null: false
  end

  create_table :posts, force: true do |t|
    t.string :title, null: false
    t.text :body, null: false
    t.boolean :published, null: false, default: false
    t.integer :views, null: false, default: 0
    t.integer :author_id
    t.timestamps
  end
  add_index :posts, :published
  add_index :posts, :author_id
  add_index :posts, :created_at
  add_index :posts, [:published, :created_at]

  create_table :comments, force: true do |t|
    t.integer :post_id, null: false
    t.string :body, null: false
    t.timestamps
  end
  add_index :comments, :post_id
end

class Author < ActiveRecord::Base
  has_many :posts, dependent: :destroy
end

class Post < ActiveRecord::Base
  belongs_to :author, optional: true
  has_many :comments, dependent: :destroy
end

class Comment < ActiveRecord::Base
  belongs_to :post
end

now = Time.now.utc

# Seed with insert_all: seed time is setup, not a measured scenario.
authors = (1..50).map { |id| { id: id, name: "Author #{id}" } }
Author.insert_all(authors)

posts = (1..10_000).map do |id|
  {
    id: id,
    title: "Post #{id}",
    body: "Body for post #{id}",
    published: id.odd?,
    views: id % 97,
    author_id: (id % 50) + 1,
    created_at: now - id,
    updated_at: now - id
  }
end
posts.each_slice(1_000) { |slice| Post.insert_all(slice) }

comments = (1..20_000).map do |id|
  {
    id: id,
    post_id: (id % 10_000) + 1,
    body: "Comment #{id}",
    created_at: now - id,
    updated_at: now - id
  }
end
comments.each_slice(1_000) { |slice| Comment.insert_all(slice) }

RNG = Random.new(42)
IDS = (1..10_000).to_a
results = {}

def measure(results, name, ops)
  started = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  yield
  seconds = Process.clock_gettime(Process::CLOCK_MONOTONIC) - started
  results[name] = { "ops" => ops, "seconds" => seconds }
  warn format("  %-20s %8d ops %8.1f ms", name, ops, seconds * 1000)
end

# A smaller run of every scenario first, so statement caches, the connection
# and SQLite's page cache are warm on both sides.
def warm
  Post.find(1)
  Post.where(published: true).order(created_at: :desc).limit(20).to_a
  Post.where(published: true).limit(20).pluck(:id, :title)
  Post.limit(5).includes(:comments).to_a
  Post.where(id: [1, 2, 3]).count
  Post.sum(:views)
  Post.limit(10).to_a
  p = Post.create!(title: "warm", body: "warm", published: false, views: 0)
  p.update!(views: 1)
  p.destroy!
  rows = [{ title: "warm", body: "warm", published: false, views: 0, author_id: 1, created_at: Time.now, updated_at: Time.now }]
  Post.insert_all(rows)
  # No automatic timestamps: the iron side writes the columns it is given,
  # and the benchmark compares the same work on both sides.
  Post.upsert_all(rows.map { |r| r.merge(id: 1, views: 2) }, record_timestamps: false)
end
warm

puts "ActiveRecord #{ActiveRecord::VERSION::STRING} / Ruby #{RUBY_VERSION} / sqlite3 #{SQLite3::VERSION}"

measure(results, "find_by_id", n(20_000, scale)) do
  count = n(20_000, scale)
  count.times { Post.find(IDS[RNG.rand(10_000)]) }
end

measure(results, "where_limit", n(2_000, scale)) do
  n(2_000, scale).times do
    Post.where(published: true).order(created_at: :desc).limit(20).to_a
  end
end

measure(results, "count", n(5_000, scale)) do
  n(5_000, scale).times { Post.where(published: true).count }
end

measure(results, "pluck", n(300, scale)) do
  n(300, scale).times { Post.where(published: true).order(:id).limit(100).pluck(:id, :title) }
end

measure(results, "preload", n(300, scale)) do
  n(300, scale).times do
    posts = Post.order(:id).limit(20).includes(:comments).to_a
    posts.each { |post| post.comments.size }
  end
end

rows_in_posts = Post.count
measure(results, "find_each", 3 * rows_in_posts) do
  3.times do
    seen = 0
    Post.find_each(batch_size: 1_000) { |_post| seen += 1 }
    raise "find_each saw #{seen}, expected #{rows_in_posts}" unless seen == rows_in_posts
  end
end

measure(results, "where_in", n(1_000, scale)) do
  n(1_000, scale).times do
    ids = Array.new(50) { IDS[RNG.rand(10_000)] }
    Post.where(id: ids).to_a
  end
end

measure(results, "exists", n(5_000, scale)) do
  n(5_000, scale).times { Post.where(id: IDS[RNG.rand(10_000)]).exists? }
end

measure(results, "sum", n(1_000, scale)) do
  n(1_000, scale).times { Post.sum(:views) }
end

measure(results, "insert", n(1_000, scale)) do
  ids = []
  n(1_000, scale).times do |i|
    post = Post.create!(title: "inserted #{i}", body: "body", published: false, views: 0, author_id: 1)
    ids << post.id
  end
  Post.where(id: ids).delete_all
end

loaded = Post.order(:id).limit(n(1_000, scale)).to_a
measure(results, "update", loaded.length) do
  loaded.each { |post| post.update!(views: post.views + 1) }
end
Post.where(id: loaded.map(&:id)).update_all("views = 0")

loaded = Post.order(:id).offset(2_000).limit(n(1_000, scale)).to_a
measure(results, "destroy", loaded.length) do
  loaded.each(&:destroy!)
end

measure(results, "transaction_insert", n(3_000, scale)) do
  Post.transaction do
    n(3_000, scale).times do |i|
      Post.create!(title: "tx #{i}", body: "body", published: false, views: 0, author_id: 2)
    end
  end
end

measure(results, "bulk_insert", 10 * n(1_000, scale)) do
  n(10, scale).times do |batch|
    rows = (0...n(1_000, scale)).map do |i|
      {
        title: "bulk #{batch}-#{i}", body: "body", published: false, views: 0,
        author_id: 3, created_at: now, updated_at: now
      }
    end
    Post.insert_all(rows)
  end
end

measure(results, "upsert_all", 10 * n(1_000, scale)) do
  n(10, scale).times do |batch|
    rows = (0...n(1_000, scale)).map do |i|
      id = (batch * n(1_000, scale)) + i + 1
      {
        id: id, title: "upserted #{id}", body: "body", published: false, views: id % 13,
        author_id: 4, created_at: now, updated_at: now
      }
    end
    Post.upsert_all(rows, record_timestamps: false)
  end
end

measure(results, "update_all", n(300, scale)) do
  n(300, scale).times { Post.where(author_id: 5).update_all(views: 0) }
end

# Seed the rows to delete before the clock starts, then delete them all in
# one statement. The iron benchmark uses the same shape.
delete_rows = (0...n(10_000, scale)).map do |i|
  { title: "delete #{i}", body: "body", published: false, views: 0, author_id: 9 }
end
delete_rows.each_slice(1_000) { |slice| Post.insert_all(slice) }
measure(results, "delete_all", delete_rows.length) do
  removed = Post.where(author_id: 9).delete_all
  raise "delete_all removed #{removed}" unless removed == delete_rows.length
end

payload = {
  "runtime" => "ruby #{RUBY_VERSION}",
  "activerecord" => ActiveRecord::VERSION::STRING,
  "sqlite3" => SQLite3::VERSION,
  "sqlite_library" => SQLite3::SQLITE_VERSION,
  "platform" => RUBY_PLATFORM,
  "measured_at" => Time.now.utc.iso8601,
  "scenarios" => results
}

File.write(options[:out], JSON.pretty_generate(payload))
puts "wrote #{options[:out]}"
ActiveRecord::Base.connection_pool.disconnect!
File.delete(db_path) if File.exist?(db_path)
