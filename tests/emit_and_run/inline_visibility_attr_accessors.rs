//! Inline visibility modifiers wrapping `attr_reader` / `attr_writer` /
//! `attr_accessor` (`private attr_reader :relation`, `protected attr_writer`,
//! `public attr_accessor`, 0-arg no-op) must both check with zero errors and
//! enforce Ruby visibility semantics at run time across classes, subclasses,
//! `class << self`, `extend self`, `module_function`, concerns (`class_methods`
//! and `included` on library includers), `Struct.new`, and ActiveRecord models.

use super::emit_and_run;
use roundhouse::project::BuildTarget;

fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .write(
            "app/queries/application_query.rb",
            r#"class ApplicationQuery
  class << self
    def resolve(*args)
      new.resolve(*args)
    end
  end

  def initialize(relation = Article.all)
    @relation = relation
  end

  private attr_reader :relation
end
"#,
        )
        .write(
            "app/queries/titled_articles_query.rb",
            r#"class TitledArticlesQuery < ApplicationQuery
  def resolve(title)
    relation.where(title: title).count
  end
end
"#,
        )
        .write(
            "app/services/visibility_probe.rb",
            r#"class VisibilityProbe
  class << self
    private attr_reader :secret_tag

    def seed_tag(val)
      @secret_tag = val
    end

    def read_secret_tag
      secret_tag
    end
  end

  def initialize(a, b, c)
    @a = a
    @b = b
    @c = c
    @overridden = "attr"
  end

  private attr_reader :a
  def public_after_private_attr
    a
  end

  private attr_reader
  def public_after_zero_arg
    :still_public
  end

  private
  public attr_reader :b
  def private_after_public_attr
    b
  end

  public
  private attr_accessor :c
  public :c

  def write_c(val)
    self.c = val
  end

  def call_private_after_public
    private_after_public_attr
  end

  private attr_reader :overridden
  def overridden
    42
  end
end
"#,
        )
        .write(
            "app/services/module_probes.rb",
            r#"module ExtSelfProbe
  extend self

  private attr_reader :secret

  def seed(val)
    @secret = val
  end

  def read_secret
    secret
  end
end

module ModFnProbe
  module_function

  private attr_reader :slot

  def doubled(n)
    n * 2
  end
end

module Mfp1Probe
  private def answer
    77
  end

  module_function :answer
end

module Smb1Probe
  self.module_function

  def triple(n)
    n * 3
  end
end

module ConcernProbe
  extend ActiveSupport::Concern

  class_methods do
    private attr_reader :cfg

    def set_cfg(val)
      @cfg = val
    end

    def read_cfg
      cfg
    end
  end

  included do
    private attr_reader :hidden_in_included

    def read_hidden
      hidden_in_included
    end
  end
end

class ConcernHost
  include ConcernProbe

  def initialize(val)
    @hidden_in_included = val
  end
end

class StructHost
  Pair = Struct.new(:x) do
    private attr_reader :y

    def compute
      @y = x * 10
      y
    end
  end
end
"#,
        )
        .edit(
            "app/models/article.rb",
            "  validates :title, presence: true\n",
            "  validates :title, presence: true\n\n  private attr_reader :memo\n\n  def stash_and_read_memo(val)\n    @memo = val\n    memo\n  end\n",
        )
}

const SCRIPT: &str = r##"
Article.create!(title: "Pub", body: "a body long enough")
Article.create!(title: "Draft", body: "a body long enough")

# 1. ApplicationQuery + subclass inheritance
q = TitledArticlesQuery.new
raise "expected 1 Pub" unless q.resolve("Pub") == 1
raise "expected class resolve == 1" unless TitledArticlesQuery.resolve("Pub") == 1
raised = false
begin
  q.relation
rescue NoMethodError
  raised = true
end
raise "relation should be private" unless raised
raise "relation must be private_instance_method" unless ApplicationQuery.private_instance_methods(false).include?(:relation)

# 2. Lexical defaults, 0-arg no-op, override, partial public override, class << self
p = VisibilityProbe.new("A", "B", "C")
raise "public_after_private_attr failed" unless p.public_after_private_attr == "A"
raise "public_after_zero_arg failed" unless p.public_after_zero_arg == :still_public
raise "b should be public" unless p.b == "B"
raise "call_private_after_public failed" unless p.call_private_after_public == "B"
raise "overridden should be public == 42" unless p.overridden == 42
raise "c reader should be public" unless p.c == "C"
p.write_c("C2")
raise "c after internal write should be C2" unless p.c == "C2"

for sym in [:a, :private_after_public_attr, :c=]
  raise "#{sym} should be private" unless VisibilityProbe.private_instance_methods(false).include?(sym)
end
for sym in [:public_after_private_attr, :public_after_zero_arg, :b, :c, :overridden]
  raise "#{sym} should be public" unless VisibilityProbe.public_instance_methods(false).include?(sym)
end

VisibilityProbe.seed_tag("topsecret")
raise "class << self secret_tag read failed" unless VisibilityProbe.read_secret_tag == "topsecret"
class_raised = false
begin
  VisibilityProbe.secret_tag
rescue NoMethodError
  class_raised = true
end
raise "VisibilityProbe.secret_tag should be private" unless class_raised

# 3. extend self
ExtSelfProbe.seed("es")
raise "ExtSelfProbe.read_secret failed" unless ExtSelfProbe.read_secret == "es"
ext_raised = false
begin
  ExtSelfProbe.secret
rescue NoMethodError
  ext_raised = true
end
raise "ExtSelfProbe.secret should be private" unless ext_raised

# 4. module_function mode preserved + mfp1 + smb1
raise "ModFnProbe.doubled failed" unless ModFnProbe.doubled(6) == 12
raise "ModFnProbe#slot should be private" unless ModFnProbe.private_instance_methods(false).include?(:slot)
raise "Mfp1Probe.answer failed" unless Mfp1Probe.answer == 77
raise "Smb1Probe.triple failed" unless Smb1Probe.triple(5) == 15

# 5. Concerns (class_methods + included on library includer)
ConcernHost.set_cfg("k")
raise "ConcernHost.read_cfg failed" unless ConcernHost.read_cfg == "k"
cfg_raised = false
begin
  ConcernHost.cfg
rescue NoMethodError
  cfg_raised = true
end
raise "ConcernHost.cfg should be private" unless cfg_raised

host = ConcernHost.new("hidden_val")
raise "ConcernHost#read_hidden failed" unless host.read_hidden == "hidden_val"
inc_raised = false
begin
  host.hidden_in_included
rescue NoMethodError
  inc_raised = true
end
raise "ConcernHost#hidden_in_included should be private" unless inc_raised

# 6. Struct.new
pair = StructHost::Pair.new(4)
raise "StructHost::Pair#compute failed" unless pair.compute == 40
struct_raised = false
begin
  pair.y
rescue NoMethodError
  struct_raised = true
end
raise "StructHost::Pair#y should be private" unless struct_raised

# 7. ActiveRecord model private attr_reader
article = Article.new(title: "Hello", body: "a body long enough")
raise "Article#stash_and_read_memo failed" unless article.stash_and_read_memo("note") == "note"
raise "Article#memo must be private" unless Article.private_instance_methods(false).include?(:memo)
model_raised = false
begin
  article.memo
rescue NoMethodError
  model_raised = true
end
raise "article.memo should raise NoMethodError" unless model_raised

puts "inline visibility attr accessors passed"
"##;

#[test]
fn inline_visibility_attr_accessors_work_end_to_end() {
    app().run_ruby(SCRIPT).assert_passes();
}

#[test]
fn inline_visibility_attr_accessors_emit_cleanly_for_spinel() {
    let (_emitted, errors) = app().emit(BuildTarget::Spinel);
    assert!(errors.is_empty(), "unexpected Spinel emit errors: {errors:#?}");
}
