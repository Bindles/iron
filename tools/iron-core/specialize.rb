# Explicit opt-in for a pure method whose generated contract is i32[] → i32.
# Keep Ruby receivers, effects, exceptions and wide values in their own VM.
class Specialization
  attr_reader :counts

  def initialize(original, native)
    @original = original
    @native = native
    @counts = Hash.new(0)
  end

  def call(values, &block)
    if !block && values.instance_of?(Array) && values.length <= 1024 &&
       values.singleton_methods.empty? &&
       values.all? { |x| x.instance_of?(Integer) && (-2**31...2**31).cover?(x) }
      begin
        result = @native.call(values)
        @counts[:native] += 1
        return result
      rescue RangeError
        # Checked overflow is retried only for the opted-in pure operation.
      end
    end
    @counts[:ruby] += 1
    @original.call(values, &block)
  end
end
