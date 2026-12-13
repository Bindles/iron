class Contribution < ActiveRecord::Base
  def self.for_batch(batch)
    Trace.event("model")
    amounts = where(batch: batch).order(:id).pluck(:amount)
    Rails.cache.write("contributions:#{batch}", amounts)
    amounts
  end
end
