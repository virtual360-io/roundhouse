# Run over the spinel port alone: `spawn_worker` is the port's own.
class EndDuringPost < Concurrent::ThreadPoolExecutor
  attr_reader :worker

  def initialize(ending)
    super(max_threads: 1)
    @ending = ending
  end

  def ended?
    @ender.join
    wait_for_termination(5)
  end

  private

  def spawn_worker
    @worker = super
    Thread.pass until @worker.stop?
    @ender = Thread.new { @ending == :kill ? kill : shutdown }
    Thread.pass until @ender.stop?
    @worker
  end
end

ran = Queue.new
pool = EndDuringPost.new(:shutdown)
raise "post" unless pool.post { ran.push(1) }
raise "shutdown" unless pool.ended?
raise "the task did not run" unless ran.size == 1

gate = Queue.new
pool = EndDuringPost.new(:kill)
pool.post do
  gate.pop
  ran.push(2)
end
raise "kill" unless pool.ended?
gate.push(1)
pool.worker.join
raise "the task went on after kill" unless ran.size == 1

class FirstStartFails < Concurrent::ThreadPoolExecutor
  private

  def spawn_worker
    @starts = (@starts || 0) + 1
    raise ThreadError, "can't create Thread" if @starts == 1
    super
  end
end

[1, 2].each do |max_threads|
  ran = Queue.new
  pool = FirstStartFails.new(max_threads: max_threads)
  failed = begin
    pool.post { ran.push(1) }
  rescue ThreadError
    "ThreadError"
  end
  raise "the first start" unless failed == "ThreadError"
  pool.post { ran.push(1) }
  pool.shutdown
  raise "the pool did not end after a failed start" unless pool.wait_for_termination(5)
  raise "the task ran #{ran.size} times" unless ran.size == 1
end
