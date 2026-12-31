# Run over concurrent-ruby 1.3.8, over the spinel port on CRuby, and on spinel.
def refused
  yield
rescue ArgumentError, KeyError, ThreadError => e
  e.class.name
end

def check(name, got, expected)
  raise "#{name}: #{got.inspect}" unless got == expected
end

map = Concurrent::Map.new
check "compute a missing key", map.compute(:a) { |old| old.nil? ? 1 : 2 }, 1
check "compute", map.compute(:a) { |old| old + 1 }, 2
check "compute with next", map.compute(:a) { |old| next old * 10 if old; 0 }, 20
check "a block that raises", refused { map.compute(:a) { |_| raise ArgumentError, "no" } }, "ArgumentError"
check "and the value after it", [map[:a], map.compute(:a) { |old| old + 1 }], [20, 21]
check "compute to nil", [map.compute(:a) { |_| nil }, map.key?(:a), map.keys], [nil, false, []]

map[:off] = false
check "a stored false", [map.key?(:off), map.fetch(:off, 1), map.put_if_absent(:off, 3), map[:off]], [true, false, false, false]
check "compute from false", map.compute(:off) { |old| old == false ? "was false" : "other" }, "was false"
map[:none] = nil
check "a stored nil", [map.key?(:none), map.fetch(:none, 1), map.put_if_absent(:none, 3), map[:none]], [true, nil, nil, nil]

check "put_if_absent", [map.put_if_absent(:p, 1), map.put_if_absent(:p, 2), map[:p]], [nil, 1, 1]
check "fetch", [map.fetch(:p, 9), map.fetch(:q, 9), map.fetch(:q, nil), map.fetch(:q) { |key| key.to_s }], [1, 9, nil, "q"]
check "fetch without a default", refused { map.fetch(:q) }, "KeyError"
check "delete", [map.delete(:p), map.delete(:p), map.key?(:p)], [1, nil, false]

made = Concurrent::Map.new { |m, key| m[key] = "made #{key}" }
check "only [] asks the default block", [made.fetch(:x, 0), made.key?(:x), made.compute(:x) { |old| old.inspect }, made.delete(:y), made[:z]], [0, false, "nil", nil, "made z"]

tens = Concurrent::Map.new
3.times { |i| tens[i] = i * 10 }
seen = []
check "each_value", tens.each_value { |value| seen << value }.equal?(tens), true
check "values", [seen, tens.values], [[0, 10, 20], [0, 10, 20]]
tens.each_pair { |key, _| tens.delete(key) if key != 1 }
check "delete inside each_pair", tens.values, [10]

map = Concurrent::Map.new
map[:one] = 1
inside = map.compute(:two) { |_| [map[:one], map.key?(:two), map.fetch(:one), map.values, map.compute_if_absent(:one) { 7 }, map.put_if_absent(:one, 8)] }
check "compute reads its map", inside, [1, false, 1, [1], 1, 1]
check "compute does not write it", refused { map.compute(:three) { |_| map[:four] = 4 } }, "ThreadError"
check "after the refusal", [map.key?(:three), map.key?(:four), map.compute(:three) { |_| 3 }], [false, false, 3]

entered = Queue.new
go = Queue.new
slow = Thread.new { map.compute(:slow) { |_| entered << 1; go.pop } }
entered.pop
check "readers beside a slow compute", [map[:one], map.key?(:slow), map.compute_if_absent(:one) { 7 }], [1, false, 1]
wrote = Queue.new
writer = Thread.new { map[:late] = 1; wrote << 1 }
check "a writer waits for it", wrote.pop(timeout: 0.1), nil
go << "done"
[slow, writer].each(&:join)
check "both wrote", [map[:slow], map[:late]], ["done", 1]

counts = Concurrent::Map.new
8.times.map { Thread.new { 500.times { counts.compute(:sum) { |old| (old || 0) + 1 } } } }.each(&:join)
check "no count is lost", counts[:sum], 4000
winners = Queue.new
10.times.map { |i| Thread.new { winners << i if counts.put_if_absent(:x, i).nil? } }.each(&:join)
check "one thread adds the key", [winners.length, winners.pop], [1, counts[:x]]
puts "concurrent map methods passed"
