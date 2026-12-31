use super::emit_and_run;

const ARTICLE_MAP_OVERLAY: &str = "  validates :title, presence: true

  LOCKS = Concurrent::Map.new

  def self.lock_for(id) = LOCKS.compute_if_absent(id) { Mutex.new }
  def self.forget_locks = LOCKS.clear
  def self.lock_ids = LOCKS.keys
  def self.lock_pairs
    pairs = []
    LOCKS.each_pair { |id, lock| pairs << [id, lock.class] }
    pairs
  end

  class << self
    def remember(id, at) = seen[id] = at
    def seen_at(id) = seen[id]

    private

    def seen
      @seen ||= Concurrent::Map.new
    end
  end
";

const MAP_SCRIPT: &str = r#"lock = Article.lock_for(1)
raise "same lock" unless lock.is_a?(Mutex) && Article.lock_for(1).equal?(lock)
raise "other lock" if Article.lock_for(2).equal?(lock)
raise "keys" unless Article.lock_ids == [1, 2]
raise "each_pair" unless Article.lock_pairs == [[1, Thread::Mutex], [2, Thread::Mutex]]
raise "clear answers the map" unless Article.forget_locks.equal?(Article::LOCKS)
raise "cleared" if Article.lock_for(1).equal?(lock)
at = Time.at(0)
raise "[]= answers the value" unless Article.remember(7, at).equal?(at)
raise "[]" unless Article.seen_at(7).equal?(at) && Article.seen_at(8).nil?
puts "concurrent map passed"
"#;

fn map_overlay() -> emit_and_run::Overlay {
    emit_and_run::real_blog().edit(
        "app/models/article.rb",
        "  validates :title, presence: true\n",
        ARTICLE_MAP_OVERLAY,
    )
}

#[test]
fn concurrent_map_runs_in_emitted_ruby() {
    let run = map_overlay().run_ruby(MAP_SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("concurrent map passed"));
}

/// Spinel loads `runtime/spinel/concurrent.rb` (not the gem). Pin the
/// new Map body on that lane when the toolchain is present.
#[test]
#[ignore = "requires the Spinel toolchain"]
fn concurrent_map_runs_on_spinel() {
    map_overlay().run_spinel(MAP_SCRIPT).assert_passes();
}

const DELIVERY: &str = r##"class Delivery < ApplicationRecord
  WAITING = Concurrent::Map.new

  class << self
    def wait(id, text)
      first = false
      WAITING.compute(id) do |previous|
        first = previous.nil?
        previous && previous.length > text.length ? previous : text
      end
      first
    end

    def waiting?(id) = WAITING.key?(id)
    def done(id) = WAITING.compute(id) { |_| nil }
    def longest = WAITING.values.map { |text| text.length }.max

    def texts
      texts = []
      WAITING.each_value { |text| texts << text }
      texts
    end

    def claim(id, name) = owners.put_if_absent(id, name).nil?
    def owner(id) = owners.fetch(id, "nobody")
    def release(id) = owners.delete(id)

    private

    def owners = @owners ||= Concurrent::Map.new
  end
end
"##;

const DELIVERIES: &str = r##"raise "wait" unless [Delivery.wait(1, "ab"), Delivery.wait(1, "a"), Delivery.wait(2, "abc")] == [true, false, true]
raise "values" unless [Delivery.texts, Delivery.longest] == [["ab", "abc"], 3]
raise "done" unless Delivery.done(1).nil? && [Delivery.waiting?(1), Delivery.waiting?(2)] == [false, true]
raise "claim" unless [Delivery.claim(1, "a"), Delivery.claim(1, "b"), Delivery.owner(1), Delivery.owner(2)] == [true, false, "a", "nobody"]
raise "release" unless Delivery.release(1) == "a" && Delivery.claim(1, "b")
"##;

fn delivery() -> emit_and_run::Overlay {
    emit_and_run::real_blog().write("app/models/delivery.rb", DELIVERY)
}

fn delivery_script() -> String {
    format!("{DELIVERIES}{}", include_str!("../support/concurrent_map.rb"))
}

#[test]
fn a_model_that_computes_and_deletes_in_a_map_checks_clean() {
    let errors = delivery().check_errors();
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn a_concurrent_map_computes_and_deletes_as_the_gem_s() {
    delivery().run_ruby(&delivery_script()).assert_passes();
}

#[test]
#[ignore = "requires the Spinel toolchain"]
fn a_concurrent_map_computes_and_deletes_as_the_gem_s_on_spinel() {
    delivery().run_spinel(&delivery_script()).assert_passes();
}
