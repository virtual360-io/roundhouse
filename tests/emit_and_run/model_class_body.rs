//! A model, Active Record or `ActiveModel`, runs its class body's statements
//! as a plain class does, or reports them: the model path dropped a call on
//! another object and a write to the class's own constant with no diagnostic
//! (issue #3572). The expected values are Ruby's.

use super::emit_and_run::{real_blog, Overlay};
use roundhouse::project::BuildTarget;

const REGISTRY: &str = r#"class Registry
  @all = []
  def self.add(owner) = @all << owner.name
  def self.all = @all
end
"#;

const HOSTED: &str = r#"module Hosted
  extend ActiveSupport::Concern
  included do
    Registry.add(self)
  end
end
"#;

const HOST: &str = r#"class Host
  include ActiveModel::Model
  CACHE = {}
  CACHE[:a] = 1
  CACHE.store(:b, 2)
  CACHE[:c] ||= 3
  LIST = []
  LIST << 1
  [2, 3].each { |x| LIST << x }
  Registry.add(self)
  attr_accessor :title
  validates :title, presence: true
  def self.seen = [CACHE, LIST]
end
"#;

fn overlay() -> Overlay {
    real_blog().write("app/services/registry.rb", REGISTRY)
}

#[test]
fn an_active_model_class_runs_what_a_plain_class_runs() {
    overlay()
        .write("app/models/concerns/hosted.rb", HOSTED)
        .write("app/models/host.rb", HOST)
        .write("app/models/guest.rb", "class Guest\n  include ActiveModel::Model\n  include Hosted\nend\n")
        // A subclass of a form is one too.
        .write("app/models/sub_host.rb", "class SubHost < Host\n  Registry.add(self)\nend\n")
        .run_ruby(
            r##"def check(got, want) = got == want || raise("#{got.inspect} is not #{want.inspect}")
check Host.seen, [{ a: 1, b: 2, c: 3 }, [1, 2, 3]]
Guest.new
SubHost.new
check Registry.all.sort, ["Guest", "Host", "SubHost"]
check Host.new(title: "t").valid?, true
puts "ran"
"##,
        )
        .assert_passes();
}

/// A statement naming an `@ivar` of the class has its own path, which already runs it.
#[test]
fn a_call_that_reads_a_class_ivar_runs_once() {
    overlay()
        .write("app/models/host.rb", "class Host\n  include ActiveModel::Model\n  @value = Registry\n  Registry.add(@value)\n  @value.add(self)\nend\n")
        .run_ruby("Host\nRegistry.all == [\"Registry\", \"Host\"] || raise(Registry.all.inspect)\nputs \"ran\"\n")
        .assert_passes();
}

/// What a plain class would not run is reported; it used to be dropped.
#[test]
fn an_active_model_class_reports_what_it_cannot_run() {
    for body in [
        "  LIST = []\n  LIST << 1 if true\n",
        "  CACHE = { n: {} }\n  CACHE[:n][:x] ||= 1\n",
        "  Registry.all << name\n",
        "  Registry.name_of = name\n",
        "  Registry.missing(self)\n",
        "  key = :a\n  Registry.add(key)\n",
        "  CACHE = {}\n  key = :a\n  CACHE[key] = 1\n",
        "  LIST = []\n  def self.bucket(key) = LIST\n  key = :a\n  bucket(key).push(1)\n",
        "  CACHE = {}\n  CACHE[:a], CACHE[:b] = 1, 2\n",
        "  @@n = 1\n",
        "  [Registry].first.add(self)\n",
        "  if true\n    Registry.add(self)\n  end\n",
    ] {
        let host = format!("class Host\n  include ActiveModel::Model\n{body}end\n");
        let (_emitted, app, errors) = overlay().write("app/models/host.rb", &host).emit_with_app(BuildTarget::Ruby);
        let errors: Vec<String> = errors.iter().map(|d| d.render(&app.sources)).collect();
        assert!(errors.iter().any(|e| e.contains("host.rb")), "not reported:\n{body}{errors:#?}");
    }
}

/// A constant a Concern's block assigns is the Concern's to Ruby, and the
/// splice writes it on the class: a write through it cannot run.
#[test]
fn a_write_to_a_concern_blocks_constant_is_an_error() {
    let hosted = "module Hosted\n  extend ActiveSupport::Concern\n  included do\n    CACHE = {}\n    CACHE[:a] = 1\n  end\nend\n";
    let (_emitted, app, errors) = overlay()
        .write("app/models/concerns/hosted.rb", hosted)
        .write("app/models/host.rb", "class Host\n  include ActiveModel::Model\n  include Hosted\nend\n")
        .emit_with_app(BuildTarget::Ruby);
    let errors: Vec<String> = errors.iter().map(|d| d.render(&app.sources)).collect();
    assert!(errors.iter().any(|e| e.contains("hosted.rb:5")), "{errors:#?}");
}

/// A top-level Concern's `Registry` is the top-level one, also where the
/// includer's namespace has its own; the replayed call would name that.
#[test]
fn a_concerns_call_that_the_includer_would_answer_differently_is_an_error() {
    let (_emitted, app, errors) = overlay()
        .write("app/services/admin/registry.rb", "module Admin\n  class Registry\n    def self.add(owner) = owner\n  end\nend\n")
        .write("app/models/concerns/hosted.rb", HOSTED)
        .write("app/models/admin/host.rb", "module Admin\n  class Host\n    include ActiveModel::Model\n    include Hosted\n  end\nend\n")
        .emit_with_app(BuildTarget::Ruby);
    let errors: Vec<String> = errors.iter().map(|d| d.render(&app.sources)).collect();
    assert!(errors.iter().any(|e| e.contains("hosted.rb:4")), "{errors:#?}");
}

/// The same for an Active Record model.
#[test]
fn an_active_record_model_runs_what_a_plain_class_runs() {
    let gauge = "class Gauge < ApplicationRecord\n  self.table_name = \"articles\"\n  include Hosted\n  CACHE = {}\n  CACHE[:a] = 1\n  LIST = []\n  [1, 2].each { |x| LIST << x }\n  Registry.add(self)\n  @enabled = true\n  Registry.add(self) if @enabled\n  def self.seen = [CACHE, LIST]\nend\n";
    overlay()
        .write("app/models/concerns/hosted.rb", HOSTED)
        .write("app/models/gauge.rb", gauge)
        .run_ruby(
            r##"Gauge.seen == [{ a: 1 }, [1, 2]] || raise(Gauge.seen.inspect)
Registry.all == ["Gauge", "Gauge", "Gauge"] || raise(Registry.all.inspect)
puts "ran"
"##,
        )
        .assert_passes();
}

#[test]
fn an_active_record_model_reports_what_it_cannot_run() {
    for body in ["  Registry.all << name\n", "  Registry.name_of = name\n", "  @@n = 1\n", "  Registry.add(self.class) if true\n", "  Registry.missing(self)\n", "  if true\n    CACHE = Registry.all\n  end\n", "  def self.add(x) = x\n  Gauge.add(1)\n"] {
        let gauge = format!("class Gauge < ApplicationRecord\n  self.table_name = \"articles\"\n{body}end\n");
        let (_emitted, app, errors) = overlay().write("app/models/gauge.rb", &gauge).emit_with_app(BuildTarget::Ruby);
        let errors: Vec<String> = errors.iter().map(|d| d.render(&app.sources)).collect();
        assert!(errors.iter().any(|e| e.contains("gauge.rb")), "not reported:\n{body}{errors:#?}");
    }
}

/// A condition only reads: the call in it does not make the statement one that
/// reaches outside, and a declaration in its branch is still named.
#[test]
fn a_condition_that_calls_another_object_is_not_itself_reported() {
    let gauge = |branch: &str| format!("class Gauge < ApplicationRecord\n  self.table_name = \"articles\"\n  {branch} if Registry.all.any?\nend\n");
    let errors = |branch: &str| -> Vec<String> {
        let (_emitted, app, errors) = overlay().write("app/models/gauge.rb", &gauge(branch)).emit_with_app(BuildTarget::Ruby);
        errors.iter().map(|d| d.render(&app.sources)).filter(|e| e.contains("gauge.rb")).collect()
    };
    assert_eq!(errors("puts 'some'"), Vec::<String>::new());
    let named = errors("positioned_by :position");
    assert!(named.len() == 1 && named[0].contains("positioned_by"), "{named:#?}");
}

/// A model calls another model's class method.
#[test]
fn an_active_record_model_runs_a_call_on_a_model() {
    overlay()
        .write("app/models/gauge.rb", "class Gauge < ApplicationRecord\n  self.table_name = \"articles\"\n  def self.all_seen = @all_seen ||= []\n  def self.see(x) = all_seen << x\nend\n")
        .write("app/models/dial.rb", "class Dial < ApplicationRecord\n  self.table_name = \"articles\"\n  def self.turn(x) = Gauge.see(x)\n  Gauge.see(name)\nend\n")
        .run_ruby("Dial.name\nGauge.all_seen == [\"Dial\"] || raise(Gauge.all_seen.inspect)\nputs \"ran\"\n")
        .assert_passes();
}
