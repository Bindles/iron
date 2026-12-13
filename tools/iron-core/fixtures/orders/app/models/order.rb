class Order < ActiveRecord::Base
  validates :total, numericality: { greater_than_or_equal_to: 0 }
  after_create_commit { Rails.cache.write("receipt:#{id}", total) }
end
