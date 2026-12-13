require "set"

class Price
  def cost
    12
  end
end

class IronFallback
  def self.sum(values, offset)
    return offset if values.empty?
    sum(values.drop(1), offset + values.first)
  end

  def self.observe(patch)
    if patch
      Price.class_eval do
        def cost
          7
        end
      end
    end
    events = []
    original = []
    refs = { "left" => original, "right" => original }
    original << refs
    lazy_values = [1, 2, 3].lazy.map { |n| events << n; n * 2 }
    before = events.dup
    first = lazy_values.first
    begin
      events << "before"
      refs.fetch("absent")
      events << "unreachable"
    rescue KeyError => e
      exception = e.class.name
    ensure
      events << "after"
    end
    {
      version: RUBY_VERSION,
      shared: refs["left"].equal?(refs["right"]),
      cyclic: refs["left"].first.equal?(refs),
      lazy: [before, first, events],
      dispatched: Price.new.public_send(:cost),
      exception: exception,
      unicode: ["café".encoding.name, "café".length, "café".bytesize],
      large: (2**80 + 1).to_s,
      set_size: Set.new([1, 1, nil]).size,
      missing: refs["unknown"],
      recursive: sum([2, -3, 5], 10)
    }
  end

  def self.call(env)
    path = env.fetch("PATH_INFO")
    case path
    when "/legacy"
      [200, {"content-type" => "application/json", "set-cookie" => ["sample=1; Path=/", "theme=blue; Path=/"]},
       [JSON.generate([env.fetch("HTTP_COOKIE"), env.fetch("QUERY_STRING")])]]
    when "/observe", "/patch"
      [200, {"content-type" => "application/json"}, [JSON.generate(observe(path == "/patch"))]]
    when "/slow"
      loop { }
    when "/fail"
      raise "private test detail"
    else
      [404, {"content-type" => "text/plain"}, ["missing"]]
    end
  end
end
