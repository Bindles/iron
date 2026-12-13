class Order < ApplicationRecord
  validates :price, presence: true
  before_save :update_total
end
