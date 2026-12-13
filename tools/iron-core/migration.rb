# Only pure array functions cross this boundary. Request handling and writes
# remain in Rails. A route must pass its recorded corpus before promotion.
class Migration
  attr_reader :ledger, :states

  def initialize(routes)
    @routes = routes
    @states = Hash.new(:ruby)
    @ledger = []
    @approved = {}
  end

  def observe(route, candidate, vectors)
    raise ArgumentError unless @routes.key?(route) && vectors.any?
    rollback(route)
    matches = vectors.count do |xs|
      input = xs.dup.freeze
      outcome(@routes.fetch(route), input) == outcome(candidate, input)
    end
    accepted = matches == vectors.size
    @ledger << {route:, event: "shadow", matches:, total: vectors.size, accepted:}
    @approved[route] = candidate if accepted
    accepted
  end

  def promote(route)
    @approved.fetch(route)
    @states[route] = :native
    @ledger << {route:, event: "native"}
  end

  def rollback(route)
    @approved.delete(route)
    @states[route] = :ruby
    @ledger << {route:, event: "ruby"}
  end

  def call(route, xs)
    target = @states[route] == :native ? @approved.fetch(route) : @routes.fetch(route)
    target.call(xs)
  end

  private

  def outcome(target, xs)
    [:ok, target.call(xs)]
  rescue ArgumentError, RangeError => e
    [:error, e.class.name, e.message]
  end
end
