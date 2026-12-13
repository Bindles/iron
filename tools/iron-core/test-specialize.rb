require_relative "specialize"
require_relative "../../target/iron-package/iron_total"
require_relative "fixtures/shop/app/services/positive_total"

total = Specialization.new(method(:positive_total), IronTotal.method(:solve))
raise unless total.call([2, -3, 5]) == 7
raise unless total.call([2**80]) == 2**80
raise unless total.call([2147483647, 1]) == 2147483648
patched = [2]
def patched.each
  yield 42
end
raise unless total.call(patched) == 42
raise unless total.counts == { native: 1, ruby: 3 }
text = "café🌏"
events = []
with_block = Specialization.new(->(xs, &block) { xs.public_send(:map, &block) }, ->(*) { raise "wrong dispatch" })
result = with_block.call([text, text]) { |v| events << v.encoding.name; v }
raise unless result.first.equal?(result.last) && result.first.equal?(text)
raise unless events == ["UTF-8", "UTF-8"]
begin
  with_block.call([1]) { raise KeyError, "missing" }
  raise "exception lost"
rescue KeyError => e
  raise unless e.message == "missing"
end
puts "guarded native specialization, overflow, dispatch, Ruby block, identity and exception parity passed"
