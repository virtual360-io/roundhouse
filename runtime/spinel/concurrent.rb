# frozen_string_literal: true
# concurrent-ruby's thread pools, barrier and Map, over spinel's own threads.
#
# THE RUBY FAMILY NEVER LOADS THIS FILE. `project::ruby_runtime_files`
# swaps it for a bare `require "concurrent"`: over there the real gem
# is in the bundle (sentry-ruby already pulls it in), and a second
# `Concurrent::ThreadPoolExecutor` beside it would reopen the gem's
# class with a different `initialize`. Same arrangement as ipaddr and
# zlib — the tree that has the real one uses it, and this port exists
# for the lane that has none.
#
# WHY A PORT AND NOT A FACADE. campfire's `WebPush::Pool` (lib/) builds
# a `Concurrent::ThreadPoolExecutor` and a `FixedThreadPool` at boot and
# posts every push-notification delivery to them; a facade that raised
# would take the message-create request down with it (the job runs
# in-process). spinel has real M:N threads with `Mutex`, `Queue` and
# `ConditionVariable` (docs/thread.md), which is everything a pool is
# made of, so the honest answer is to run the tasks.
#
# ONLY THE SURFACE THE APP AND ITS SUITE REACH IS PORTED — `post`,
# `shutdown`, `kill`, `wait_for_termination`, `completed_task_count`
# and the size readers — plus `SingleThreadExecutor`, `ScheduledTask`
# without its rescheduling, `CyclicBarrier#wait` for the
# race-condition test, and `Map`'s readers, `compute`,
# the `_if_absent` pair and `delete`, with its default block. The gem's tuning
# knobs (`idletime`, `min_threads` pre-spawn) are accepted where a caller passes them and
# do nothing: a worker here is a green thread parked on a Queue, which
# costs nothing to keep.
#
# Semantics kept from the gem, because the suite observes them:
# * A task posted when no worker is idle and the pool is under
#   `max_threads` spawns a worker; otherwise it queues; a queue at
#   `max_queue` (when > 0) refuses it, as does a pool after `shutdown`:
#   `RejectedExecutionError` under the `:abort` policy, the gem's
#   default, false under `:discard`, the single thread executor's.
# * `completed_task_count` counts tasks that RAN, raised or not. The
#   pool never lets a task's exception escape the worker.
# * `shutdown` lets queued tasks drain; `kill` drops them and stops the
#   workers; `wait_for_termination(t)` answers whether every worker
#   exited within `t` seconds.
#
# Two shapes are avoided on purpose, each a filed spinel gap:
# * Liveness is a counter the worker decrements on exit, not
#   `Thread#alive?` — through an Array element that method raises
#   (matz/spinel#4463).
# * No block posted from inside this file captures an iteration
#   parameter — a `&blk` stored for later shares the cell
#   (matz/spinel#4462). Callers' blocks are theirs to write.
module Concurrent
  class RejectedExecutionError < StandardError
  end

  class CancelledOperationError < StandardError
  end

  class ThreadPoolExecutor
    def initialize(min_threads: 0, max_threads: 8, max_queue: 0, idletime: 60, fallback_policy: :abort)
      @max_threads = max_threads
      @max_queue = max_queue
      raise ArgumentError, "#{fallback_policy} is not a valid fallback policy" unless [:abort, :discard, :caller_runs].include?(fallback_policy)
      @fallback_policy = fallback_policy
      @queue = Queue.new
      @lock = Mutex.new
      @workers = []
      @live = 0
      @idle = 0
      @completed = 0
      @running = true
    end

    def max_length
      @max_threads
    end

    def length
      n = 0
      @lock.synchronize { n = @live }
      n
    end

    def queue_length
      @queue.size
    end

    def completed_task_count
      n = 0
      @lock.synchronize { n = @completed }
      n
    end

    def running?
      r = false
      @lock.synchronize { r = @running }
      r
    end

    def shutdown?
      done = false
      @lock.synchronize { done = !@running && @live == 0 }
      done
    end

    # The gem spawns when no worker is READY — parked on the queue
    # waiting for a task. A worker counts itself idle only around its
    # own `pop`, so a burst of posts ahead of the first pick-up grows
    # the pool toward `max_threads` rather than queueing on one thread.
    def post(&task)
      raise ArgumentError, "no block given" if task.nil?
      refusal = ""
      @lock.synchronize do
        if !@running
          refusal = "pool is shut down"
        elsif @idle == 0 && @live < @max_threads
          # A worker takes this lock before its first task, so `kill` cannot miss it.
          @workers.push(spawn_worker)
          @live += 1
        elsif @max_queue > 0 && @queue.size >= @max_queue
          refusal = "queue is full"
        end
        @queue.push(task) if refusal.empty?
      end
      return fall_back(refusal, &task) unless refusal.empty?
      true
    end

    def <<(task)
      post(&task)
      self
    end

    # Closing the queue is the shutdown signal: a worker's `pop` answers
    # nil once the queue is closed AND drained, so queued tasks still
    # run and the worker exits after the last one.
    def shutdown
      @lock.synchronize { @running = false }
      @queue.close
      nil
    end

    def kill
      ws = []
      @lock.synchronize do
        @running = false
        ws = @workers.dup
      end
      @queue.close
      @queue.clear
      ws.each { |w| w.kill }
      @lock.synchronize { @live = 0 }
      nil
    end

    # Seconds as a Float rather than a `Time?` deadline: a nil-guarded
    # `Time >= deadline` on the nullable raised at run time on spinel.
    def wait_for_termination(timeout = nil)
      deadline = timeout.nil? ? -1.0 : Time.now.to_f + timeout.to_f
      loop do
        return true if length == 0
        return false if deadline >= 0.0 && Time.now.to_f >= deadline
        sleep 0.005
      end
    end

    private

    def fall_back(refusal, &task)
      raise RejectedExecutionError, refusal if @fallback_policy == :abort
      return false if @fallback_policy == :discard
      begin
        task.call
      rescue StandardError
        nil
      end
      true
    end

    def spawn_worker
      Thread.new do
        loop do
          @lock.synchronize { @idle += 1 }
          task = @queue.pop
          @lock.synchronize { @idle -= 1 }
          break if task.nil?
          begin
            task.call
          rescue Exception => e
            nil
          end
          @lock.synchronize { @completed += 1 }
        end
        @lock.synchronize do
          # Not below the 0 that `kill` sets.
          @live -= 1 if @live > 0
          @workers.delete(Thread.current)
        end
      end
    end
  end

  class FixedThreadPool < ThreadPoolExecutor
    def initialize(num_threads, max_queue: 0, fallback_policy: :abort)
      super(min_threads: num_threads, max_threads: num_threads, max_queue: max_queue, fallback_policy: fallback_policy)
    end
  end

  class SingleThreadExecutor < ThreadPoolExecutor
    def initialize(options = {})
      options.each_key { |name| raise ArgumentError, "unknown keyword: #{name.inspect}" unless name == :fallback_policy }
      super(min_threads: 1, max_threads: 1, fallback_policy: options.fetch(:fallback_policy, :discard))
    end
  end

  # Not the gem's table: a Mutex around each touch of one Hash. The block
  # of `compute` or `compute_if_absent` runs under the write lock alone,
  # as in the gem's MRI backend: readers go on beside it, and it may read
  # the map but not write it (ThreadError).
  class Map
    MISSING = Object.new

    def initialize(&default)
      @hash = {}
      @lock = Mutex.new
      @write_lock = Mutex.new
      @default = default
    end

    # Not inside the lock: the default block writes back through `[]=` (tzinfo's StringDeduper), and the Mutex is not reentrant.
    def [](key)
      value = stored(key)
      return value unless MISSING.equal?(value)
      return nil if @default.nil?
      @default.call(self, key)
    end

    def []=(key, value)
      @write_lock.synchronize { store(key, value) }
      value
    end

    def key?(key)
      !MISSING.equal?(stored(key))
    end

    def fetch(key, default = MISSING)
      value = stored(key)
      return value unless MISSING.equal?(value)
      return yield(key) if block_given?
      raise KeyError, "key not found" if MISSING.equal?(default)
      default
    end

    def compute_if_absent(key)
      value = stored(key)
      return value unless MISSING.equal?(value)
      @write_lock.synchronize do
        value = stored(key)
        if MISSING.equal?(value)
          value = yield
          store(key, value)
        end
      end
      value
    end

    def put_if_absent(key, value)
      added = false
      present = compute_if_absent(key) do
        added = true
        value
      end
      added ? nil : present
    end

    def compute(key)
      value = nil
      @write_lock.synchronize do
        previous = stored(key)
        value = yield(MISSING.equal?(previous) ? nil : previous)
        value.nil? ? remove(key) : store(key, value)
      end
      value
    end

    def delete(key)
      value = nil
      @write_lock.synchronize { value = remove(key) }
      value
    end

    def clear
      @write_lock.synchronize { @lock.synchronize { @hash.clear } }
      self
    end

    def keys
      keys = []
      @lock.synchronize { keys = @hash.keys }
      keys
    end

    def values
      values = []
      @lock.synchronize { values = @hash.values }
      values
    end

    def each_value
      values.each { |value| yield value }
      self
    end

    # Over a copy, not under the lock: the block may write the map (the gem's backend walks a copy too), and the Mutex is not reentrant.
    def each_pair
      pairs = []
      @lock.synchronize { pairs = @hash.to_a }
      pairs.each { |pair| yield pair[0], pair[1] }
      self
    end

    private

    def stored(key)
      value = MISSING
      @lock.synchronize { value = @hash[key] if @hash.key?(key) }
      value
    end

    def store(key, value)
      @lock.synchronize { @hash[key] = value }
    end

    def remove(key)
      value = nil
      @lock.synchronize { value = @hash.delete(key) }
      value
    end
  end

  # `parties` threads call `wait`; each blocks until all have, then all
  # proceed together. Reusable: the generation counter is what lets a
  # late arrival tell "everyone left" from "nobody came yet".
  class CyclicBarrier
    def initialize(parties)
      @parties = parties
      @waiting = 0
      @generation = 0
      @lock = Mutex.new
      @cv = ConditionVariable.new
    end

    def parties
      @parties
    end

    def number_waiting
      n = 0
      @lock.synchronize { n = @waiting }
      n
    end

    def wait(timeout = nil)
      @lock.synchronize do
        gen = @generation
        @waiting += 1
        if @waiting == @parties
          @waiting = 0
          @generation += 1
          @cv.broadcast
        else
          while gen == @generation
            @cv.wait(@lock)
          end
        end
      end
      true
    end
  end

  # Counting semaphore: `try_acquire(permits, timeout)` acquires `permits`
  # slots if available before `timeout` seconds elapse; `release(permits)`
  # returns them.
  class Semaphore
    def initialize(count)
      @permits = count.to_i
      @lock = Mutex.new
      @cv = ConditionVariable.new
    end

    def available_permits
      n = 0
      @lock.synchronize { n = @permits }
      n
    end

    def acquire(permits = 1)
      need = permits.to_i
      @lock.synchronize do
        while @permits < need
          @cv.wait(@lock)
        end
        @permits -= need
      end
      nil
    end

    def try_acquire(permits = 1, timeout = nil)
      need = permits.to_i
      deadline = timeout.nil? ? nil : Process.clock_gettime(Process::CLOCK_MONOTONIC) + timeout.to_f
      @lock.synchronize do
        loop do
          if @permits >= need
            @permits -= need
            return true
          end
          return false if deadline.nil?
          remaining = deadline - Process.clock_gettime(Process::CLOCK_MONOTONIC)
          return false if remaining <= 0
          @cv.wait(@lock, remaining)
        end
      end
    end

    def release(permits = 1)
      n = permits.to_i
      @lock.synchronize do
        @permits += n
        @cv.broadcast
      end
      nil
    end
  end

  # Write-once synchronization cell: callers block in `wait` / `value!` until
  # the producer calls `set(value)` or `fail(error)`.
  class IVar
    def initialize
      @lock = Mutex.new
      @cv = ConditionVariable.new
      @state = :pending
      @value = nil
      @reason = nil
    end

    def complete?
      done = false
      @lock.synchronize { done = settled? }
      done
    end

    def fulfilled?
      ok = false
      @lock.synchronize { ok = @state == :fulfilled }
      ok
    end

    def rejected?
      bad = false
      @lock.synchronize { bad = @state == :rejected }
      bad
    end

    def set(value)
      @lock.synchronize do
        return false unless @state == :pending
        @value = value
        @state = :fulfilled
        @cv.broadcast
      end
      self
    end

    def fail(reason = StandardError.new)
      @lock.synchronize do
        return false unless @state == :pending
        @reason = reason
        @state = :rejected
        @cv.broadcast
      end
      self
    end

    def wait(timeout = nil)
      deadline = timeout.nil? ? nil : Process.clock_gettime(Process::CLOCK_MONOTONIC) + timeout.to_f
      @lock.synchronize do
        until settled?
          if deadline.nil?
            @cv.wait(@lock)
          else
            remaining = deadline - Process.clock_gettime(Process::CLOCK_MONOTONIC)
            break if remaining <= 0
            @cv.wait(@lock, remaining)
          end
        end
      end
      self
    end

    def value(timeout = nil)
      wait(timeout)
      @lock.synchronize { @state == :fulfilled ? @value : nil }
    end

    def value!(timeout = nil)
      wait(timeout)
      state = nil
      val = nil
      err = nil
      @lock.synchronize do
        state = @state
        val = @value
        err = @reason
      end
      raise err if state == :rejected && !err.nil?
      val
    end

    def reason
      err = nil
      @lock.synchronize { err = @reason }
      err
    end

    private

    def settled?
      @state == :fulfilled || @state == :rejected
    end
  end

  # A thread waits for each task, where the gem keeps one timer thread and a queue: a green thread costs little.
  class ScheduledTask < IVar
    # Not `new(delay, &task)`: spinel refuses a caller's block that reads a local once `new` passes it on.
    def self.execute(delay, options = {}, &task)
      new(delay, options, task).execute
    end

    def initialize(delay, options = {}, held = nil, &block)
      task = block || held
      raise ArgumentError, "no block given" if task.nil?
      raise ArgumentError, "seconds must be greater than zero" if delay.to_f < 0.0
      options.each_key { |name| raise ArgumentError, "unknown keyword: #{name.inspect}" unless name == :executor }
      executor = options[:executor]
      raise ArgumentError, "executor not recognized by '#{executor}'" unless executor.nil? || executor.is_a?(ThreadPoolExecutor)
      super()
      @state = :unscheduled
      @delay = delay.to_f
      @executor = executor
      @task = task
    end

    def initial_delay
      @delay
    end

    def unscheduled?
      in_state?(:unscheduled)
    end

    def pending?
      in_state?(:pending)
    end

    def processing?
      in_state?(:processing)
    end

    def execute
      return self unless move(:unscheduled, :pending)
      # The gem's timer hands a task this near to the executor in the caller's thread.
      if @delay <= 0.01
        hand_over
      else
        Thread.new do
          wait(@delay)
          begin
            hand_over if pending?
          rescue RejectedExecutionError
            nil
          end
        end
      end
      self
    end

    def cancel
      cancelled = false
      @lock.synchronize do
        if @state == :pending || @state == :unscheduled
          @state = :rejected
          @reason = CancelledOperationError.new
          @cv.broadcast
          cancelled = true
        end
        nil
      end
      cancelled
    end

    private :set, :fail

    private

    def in_state?(state)
      here = false
      @lock.synchronize { here = @state == state }
      here
    end

    def move(from, to)
      moved = false
      @lock.synchronize do
        if @state == from
          @state = to
          moved = true
        end
        nil
      end
      moved
    end

    def hand_over
      if @executor.nil?
        Thread.new { run }
      else
        @executor.post { run }
      end
      nil
    end

    def run
      return unless move(:pending, :processing)
      value = nil
      reason = nil
      begin
        value = @task.call
      rescue Exception => e
        reason = e
      end
      @lock.synchronize do
        @value = value
        @reason = reason
        @state = reason.nil? ? :fulfilled : :rejected
        @cv.broadcast
      end
      nil
    end
  end
end
