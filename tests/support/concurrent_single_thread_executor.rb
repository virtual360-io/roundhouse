# Run over concurrent-ruby 1.3.8, over the spinel port on CRuby, and on spinel.
def refused
  yield
rescue ArgumentError, Concurrent::RejectedExecutionError => e
  e.class.name
end

def check(name, got, expected)
  raise "#{name}: #{got.inspect}" unless got == expected
end

log = Queue.new
line = Concurrent::SingleThreadExecutor.new
check "post", line.post { log.push(1) }, true
line.post { raise "boom" }
line.post { log.push(2) }
check "a raise between", [log.pop, log.pop], [1, 2]
4.times { |i| line.post { log.push([i, Thread.current]) } }
ran = 4.times.map { log.pop }
check "order", ran.map(&:first), [0, 1, 2, 3]
check "one thread", ran.map(&:last).uniq.size, 1
check "sizes", [line.max_length, line.length], [1, 1]
check "post without a block", refused { line.post }, "ArgumentError"

gate = Queue.new
line.post { gate.pop }
line.post { log.push("drained") }
line.shutdown
check "draining", [line.running?, line.shutdown?], [false, false]
check "post after shutdown", line.post { log.push("late") }, false
gate.push(1)
check "wait_for_termination", line.wait_for_termination(5), true
check "a queued task still ran", log.pop, "drained"
check "the late one did not", log.empty?, true
check "ended", line.shutdown?, true

aborts = Concurrent::SingleThreadExecutor.new(fallback_policy: :abort)
aborts.shutdown
check "abort", refused { aborts.post { } }, "Concurrent::RejectedExecutionError"
here = Concurrent::SingleThreadExecutor.new(fallback_policy: :caller_runs)
here.shutdown
check "caller_runs", here.post { log.push(Thread.current) }, true
check "in the caller's thread", log.pop.equal?(Thread.current), true
check "caller_runs, a raise", here.post { raise "boom" }, true
options = { fallback_policy: :caller_runs }
from_hash = [Concurrent::SingleThreadExecutor.new({ fallback_policy: :caller_runs }), Concurrent::SingleThreadExecutor.new(options)]
from_hash.each(&:shutdown)
check "options in a Hash", from_hash.map { |executor| executor.post { } }, [true, true]
check "no such policy", refused { Concurrent::SingleThreadExecutor.new(fallback_policy: :retry) }, "ArgumentError"

# The pools that were there before.
pool = Concurrent::FixedThreadPool.new(1)
check "pool, post without a block", refused { pool.post }, "ArgumentError"
pool.post { gate.pop }
pool.shutdown
check "pool, draining", pool.shutdown?, false
check "pool, post after shutdown", refused { pool.post { } }, "Concurrent::RejectedExecutionError"
gate.push(1)
check "pool, wait_for_termination", pool.wait_for_termination(5), true
check "pool, ended", pool.shutdown?, true
{ abort: "Concurrent::RejectedExecutionError", discard: false, caller_runs: true }.each do |policy, answer|
  fixed = Concurrent::FixedThreadPool.new(1, fallback_policy: policy)
  fixed.shutdown
  check "pool, #{policy}", refused { fixed.post { } }, answer
end
check "pool, no such policy", refused { Concurrent::FixedThreadPool.new(1, fallback_policy: :retry) }, "ArgumentError"
full = Concurrent::ThreadPoolExecutor.new(min_threads: 1, max_threads: 1, max_queue: 1, fallback_policy: :discard)
full.post { log.push("busy"); gate.pop }
log.pop
check "a full queue, discard", [full.post { }, full.post { }], [true, false]
gate.push(1)
20.times do
  killed = Concurrent::FixedThreadPool.new(2)
  6.times { killed.post { Thread.pass } }
  killed.kill
  check "killed", [killed.wait_for_termination(5), killed.length, killed.shutdown?], [true, 0, true]
end
puts "single thread executor passed"
