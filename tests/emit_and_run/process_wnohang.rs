//! `Process.wait2(pid, Process::WNOHANG)`: nil while the child runs, the pair once it has ended.

use super::emit_and_run;
use roundhouse::project::BuildTarget;

const PROBE: &str = r##"class ChildWait
  def initialize(pid)
    @pid = pid
    @lock = Mutex.new
  end

  def exitstatus
    until @lock.synchronize { @status ||= Process.wait2(@pid, Process::WNOHANG)&.last }
      sleep 0.02
    end
    @status.exitstatus
  end

  def self.gather(ended)
    while (pid, status = Process.wait2(-1, Process::WNOHANG))
      ended << [pid, status.exitstatus]
    end
  end
end
"##;

const ASSERTIONS: &str = r##"# A child ends once its file is there, so the calls before that find it running. After 10 seconds it ends without.
def child(file, code) = Process.spawn("n=0; until [ -e #{file} ] || [ $n -ge 500 ]; do n=$((n + 1)); sleep 0.02; done; exit #{code}")

pid = child("wnohang-one", 3)
raise "it blocked" unless Process.wait2(pid, Process::WNOHANG).nil?
File.write("wnohang-one", "")
raise "exitstatus" unless ChildWait.new(pid).exitstatus == 3

first = Process.spawn("exit 4")
second = child("wnohang-two", 5)
seen = []
begin
  loop do
    ChildWait.gather(seen)
    File.write("wnohang-two", "") if seen == [[first, 4]]
    sleep 0.02
  end
rescue Errno::ECHILD
  raise seen.inspect unless seen == [[first, 4], [second, 5]]
end
puts "wnohang passed"
"##;

#[test]
fn a_wait_that_does_not_block_answers_as_ruby_s() {
    emit_and_run::real_blog().write("app/models/child_wait.rb", PROBE).run_ruby(ASSERTIONS).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_wait_that_does_not_block_answers_as_ruby_s_on_spinel() {
    emit_and_run::real_blog().write("app/models/child_wait.rb", PROBE).run_spinel(ASSERTIONS).assert_passes();
}

#[test]
fn every_target_but_the_ruby_family_refuses_it() {
    let answers = [BuildTarget::Blog, BuildTarget::Ruby, BuildTarget::Jruby, BuildTarget::Spinel];
    for &target in BuildTarget::ALL {
        let (_, errors) = emit_and_run::real_blog().write("app/models/child_wait.rb", PROBE).emit(target);
        let refused = errors.iter().any(|e| e.contains("`Process::WNOHANG`"));
        assert_eq!(refused, !answers.contains(&target), "{}: {errors:#?}", target.as_str());
    }
}

/// An app's own `Process`, below its namespace, is the one its code reads.
#[test]
fn an_app_s_own_process_keeps_its_constant() {
    let own = "module Billing\n  module Process\n    WNOHANG = \"paper\"\n  end\n\n  def self.label = Process::WNOHANG.upcase\nend\n";
    let app = || emit_and_run::real_blog().write("app/models/billing.rb", own);
    app().run_ruby("raise Billing.label unless Billing.label == \"PAPER\"\n").assert_passes();
    let (_, errors) = app().emit(BuildTarget::Typescript);
    assert!(!errors.iter().any(|e| e.contains("`Process::WNOHANG`")), "{errors:#?}");
}
