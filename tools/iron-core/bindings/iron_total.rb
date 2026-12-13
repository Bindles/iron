require "fiddle/import"
module IronTotal
  module Native
    extend Fiddle::Importer
    dlload File.expand_path("iron_total.%EXT%", __dir__)
    extern "long long iron_solve(void*, size_t)"
  end

  def self.solve(xs)
    unless xs.is_a?(Array) && xs.length <= 1024 && xs.all? { |x| x.is_a?(Integer) && (-2**31...2**31).cover?(x) }
      raise ArgumentError, "invalid"
    end
    value = Native.iron_solve(xs.pack("l*"), xs.length)
    raise RangeError, "overflow" unless (-2**31...2**31).cover?(value)
    value
  end
end
