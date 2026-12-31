//! `Concurrent::SingleThreadExecutor` and `ScheduledTask`: the gem's on the ruby family,
//! `runtime/spinel/concurrent.rb`'s on spinel.

use super::emit_and_run;
use roundhouse::project::BuildTarget;

const RETRY_LINE: &str = r##"class RetryLine
  WORKER = Concurrent::SingleThreadExecutor.new

  def initialize(log)
    @log = log
  end

  def post(name)
    WORKER.post { @log.push(name) }
  end
end
"##;

const POSTS: &str = r##"names = Queue.new
retries = RetryLine.new(names)
raise "post" unless retries.post("one") && retries.post("two")
raise "order" unless [names.pop, names.pop] == ["one", "two"]
"##;

fn retry_line() -> emit_and_run::Overlay {
    emit_and_run::real_blog().write("app/models/retry_line.rb", RETRY_LINE)
}

fn single_thread_script() -> String {
    format!("{POSTS}{}", include_str!("../support/concurrent_single_thread_executor.rb"))
}

fn assert_strict_targets_refuse(app: fn() -> emit_and_run::Overlay, name: &str) {
    let answers = [BuildTarget::Blog, BuildTarget::Ruby, BuildTarget::Jruby, BuildTarget::Spinel];
    for &target in BuildTarget::ALL {
        let (_, errors) = app().emit(target);
        let refused = errors.iter().any(|e| e.contains(name));
        assert_eq!(refused, !answers.contains(&target), "{}: {errors:#?}", target.as_str());
    }
}

#[test]
fn a_single_thread_executor_answers_as_the_gem_s() {
    retry_line().run_ruby(&single_thread_script()).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_single_thread_executor_answers_as_the_gem_s_on_spinel() {
    retry_line().run_spinel(&single_thread_script()).assert_passes();
}

#[test]
fn every_target_but_the_ruby_family_refuses_a_single_thread_executor() {
    assert_strict_targets_refuse(retry_line, "Concurrent::SingleThreadExecutor");
}

const RETRIES: &str = r##"class Retries
  WORKER = Concurrent::SingleThreadExecutor.new

  def initialize(log)
    @log = log
  end

  def schedule(name, delay)
    Concurrent::ScheduledTask.execute(delay, executor: WORKER) do
      begin
        @log.push(name)
        schedule("#{name} again", delay) if name == "slow"
        raise ArgumentError, "quick failed" if name == "quick"
      rescue StandardError => error
        @log.push(error.message)
      end
    end
  end

  def check(attempt)
    Concurrent::ScheduledTask.execute(0.02) { @log.push(attempt + 1) }
  end

  def repeat(delay = nil, &step)
    step.call(!delay.nil?)
  rescue ArgumentError
    repeat_later(0.02, &step)
  end

  def repeat_later(delay, &step)
    Concurrent::ScheduledTask.execute(delay, executor: WORKER) do
      repeat(delay, &step)
    rescue StandardError => error
      @log.push(error.message)
    end
  end
end
"##;

const SCHEDULES: &str = r##"names = Queue.new
retries = Retries.new(names)
retries.schedule("slow", 0.3)
retries.schedule("quick", 0.1)
got = 4.times.map { names.pop }
raise got.inspect unless got == ["quick", "quick failed", "slow", "slow again"]
retries.check(1)
raise "check" unless names.pop == 2
retries.repeat do |repeated|
  raise ArgumentError, "busy" unless repeated
  names.push("repeated")
end
raise "repeat" unless names.pop == "repeated"
"##;

fn retries() -> emit_and_run::Overlay {
    emit_and_run::real_blog().write("app/models/retries.rb", RETRIES)
}

fn scheduled_script() -> String {
    format!("{SCHEDULES}{}", include_str!("../support/concurrent_scheduled_task.rb"))
}

#[test]
fn a_scheduled_task_answers_as_the_gem_s() {
    retries().run_ruby(&scheduled_script()).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_scheduled_task_answers_as_the_gem_s_on_spinel() {
    retries().run_spinel(&scheduled_script()).assert_passes();
}

#[test]
fn every_target_but_the_ruby_family_refuses_a_scheduled_task() {
    assert_strict_targets_refuse(retries, "Concurrent::ScheduledTask");
}

/// Not a call the port has no method for, nor one the gem keeps to itself.
#[test]
fn what_the_port_leaves_out_of_a_scheduled_task_is_an_error() {
    for call in ["reschedule", "reset", "schedule_time", "set", "fail"] {
        let source = format!("class Later < ApplicationRecord\n  def self.ask = Concurrent::ScheduledTask.new(1) {{ 1 }}.{call}\nend\n");
        let errors = emit_and_run::real_blog().write("app/models/later.rb", &source).check_errors();
        assert!(errors.iter().any(|e| e.contains(&format!("`{call}` on Concurrent::ScheduledTask"))), "{call}: {errors:#?}");
    }
}
