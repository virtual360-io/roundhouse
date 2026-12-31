# Run over concurrent-ruby 1.3.8, over the spinel port on CRuby, and on spinel.
class Odd < Exception
end

def refusal
  yield
  "none"
rescue ArgumentError, Concurrent::RejectedExecutionError => e
  e.class.name
end

def expect(name, got, wanted)
  raise "#{name}: #{got.inspect}" unless got == wanted
end

def now = Process.clock_gettime(Process::CLOCK_MONOTONIC)

seen = Queue.new
gate = Queue.new
one = Concurrent::SingleThreadExecutor.new
one.post { gate.pop }
slow = Concurrent::ScheduledTask.execute(0.3, executor: one) { seen.push("slow"); :slow }
quick = Concurrent::ScheduledTask.execute(0.1, executor: one) { seen.push("quick"); :quick }
expect "execute answers the task", [slow.is_a?(Concurrent::ScheduledTask), slow.pending?, slow.complete?], [true, true, false]
gate.push(1)
expect "two tasks", [seen.pop, seen.pop].sort, ["quick", "slow"]
expect "values", [slow.value(5), quick.value(5)], [:slow, :quick]
expect "states", [slow.fulfilled?, slow.rejected?, slow.complete?, slow.pending?], [true, false, true, false]
[0.2, 0.05].each do |delay|
  started = now
  expect "waits its delay", Concurrent::ScheduledTask.execute(delay, executor: one) { now - started >= delay }.value(5), true
end

bad = Concurrent::ScheduledTask.execute(0.05, executor: one) { raise "boom" }
after = Concurrent::ScheduledTask.execute(0.1, executor: one) { "after" }
expect "a raise", [bad.value(5), bad.rejected?, bad.complete?, bad.reason.message], [nil, true, true, "boom"]
expect "the executor goes on", after.value(5), "after"
raised = nil
begin
  bad.value!
rescue RuntimeError => e
  raised = e.message
end
expect "value!", raised, "boom"
odd = Concurrent::ScheduledTask.execute(0.02, executor: one) { raise Odd, "odd" }
expect "any Exception", [odd.value(5), odd.reason.message], [nil, "odd"]
expect "after any Exception", Concurrent::ScheduledTask.execute(0.02, executor: one) { 7 }.value(5), 7

expect "delay 0", Concurrent::ScheduledTask.execute(0, executor: one) { :now }.value(5), :now
expect "a negative delay", refusal { Concurrent::ScheduledTask.execute(-1, executor: one) { } }, "ArgumentError"
expect "no block", refusal { Concurrent::ScheduledTask.execute(1, executor: one) }, "ArgumentError"
expect "no such executor", refusal { Concurrent::ScheduledTask.execute(1, executor: :nonsense) { } }, "ArgumentError"

expect "no executor", Concurrent::ScheduledTask.execute(0.02) { :own }.value(5), :own
expect "nil for the executor", Concurrent::ScheduledTask.execute(0.02, executor: nil) { :own }.value(5), :own
2.times { Concurrent::ScheduledTask.execute(0.02) { seen.push("in"); gate.pop; seen.push("out") } }
expect "without one, both run together", [seen.pop, seen.pop], ["in", "in"]
2.times { gate.push(1) }
expect "and end", [seen.pop, seen.pop], ["out", "out"]

options = { executor: one }
one.post { gate.pop }
queued = [
  Concurrent::ScheduledTask.execute(0.02, { executor: one }) { :braces },
  Concurrent::ScheduledTask.execute(0.02, options) { :variable },
  Concurrent::ScheduledTask.new(0.02, { executor: one }) { :new_braces }.execute,
  Concurrent::ScheduledTask.new(0.02, options) { :new_variable }.execute,
]
expect "options in a Hash wait for their executor", queued.map { |task| task.value(0.1) }, [nil, nil, nil, nil]
gate.push(1)
expect "and run on it", queued.map { |task| task.value(5) }, [:braces, :variable, :new_braces, :new_variable]

lazy = Concurrent::ScheduledTask.new(0.02, executor: one) { :lazy }
expect "new does not start it", [lazy.unscheduled?, lazy.pending?, lazy.complete?, lazy.initial_delay], [true, false, false, 0.02]
expect "execute does", [lazy.execute.equal?(lazy), lazy.value(5), lazy.execute.equal?(lazy)], [true, :lazy, true]

gone = Concurrent::ScheduledTask.execute(60, executor: one) { seen.push("cancelled") }
expect "a longer delay does not hold it up", Concurrent::ScheduledTask.execute(0.02, executor: one) { :short }.value(5), :short
expect "cancel", [gone.cancel, gone.rejected?, gone.value(5), gone.cancel], [true, true, nil, false]
expect "its reason", gone.reason.is_a?(Concurrent::CancelledOperationError), true
one.post { seen.push("held"); gate.pop }
seen.pop
soon = Concurrent::ScheduledTask.execute(0.02, executor: one) { seen.push("cancelled") }
sleep 0.005 until one.queue_length == 1
soon.cancel
gate.push(1)
expect "cancelled before it ran", [soon.rejected?, soon.value(5)], [true, nil]
expect "a cancelled task does not run", Concurrent::ScheduledTask.execute(0.2, executor: one) { seen.empty? }.value(5), true
expect "cancel after the end", [lazy.cancel, lazy.value(5)], [false, :lazy]
busy = Concurrent::ScheduledTask.execute(0.02, executor: one) { seen.push("busy"); gate.pop }
seen.pop
expect "processing", [busy.processing?, busy.pending?, busy.complete?, busy.cancel], [true, false, false, false]
expect "a wait that ends first", [busy.value(0.02), busy.complete?], [nil, false]
gate.push(1)
expect "wait answers the task", busy.wait(5).equal?(busy), true

closed = Concurrent::SingleThreadExecutor.new
closed.shutdown
expect "a closed executor", Concurrent::ScheduledTask.execute(0.02, executor: closed) { 1 }.value(0.2), nil
aborts = Concurrent::SingleThreadExecutor.new(fallback_policy: :abort)
aborts.shutdown
expect "an aborting one", Concurrent::ScheduledTask.execute(0.02, executor: aborts) { 1 }.value(0.2), nil
expect "an aborting one, delay 0", refusal { Concurrent::ScheduledTask.execute(0, executor: aborts) { 1 } }, "Concurrent::RejectedExecutionError"

# Nothing of these runs, and neither holds the process.
Concurrent::ScheduledTask.execute(60) { seen.push("too late") }
Concurrent::ScheduledTask.execute(60, executor: one) { seen.push("too late") }
puts "scheduled task passed"
