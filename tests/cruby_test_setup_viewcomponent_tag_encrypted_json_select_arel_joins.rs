//! End-to-end CRuby & compiler regressions for:
//! 1. Multiple `setup` blocks on `ActiveSupport::TestCase` and `setup`/`teardown`
//!    callbacks on reopened `ActionDispatch::IntegrationTest` in `test/test_helper.rb`.
//! 2. `method_missing_calls` preserving ActionView helpers (`tag`, `content_tag`, etc.)
//!    on `ViewComponent::Base` / `ActionView::Helpers` classes so `tag_builder` lowers them.
//! 3. `attribute :col, :json[, default: -> { {} }]` on `text`/`string` columns composed
//!    with `encrypts :col`.
//! 4. `ActiveRecord::Base#has_changes_to_save?` and timestamp stamping not calling
//!    a model's overridden `changed?` method.
//! 5. `ActiveRecord::Relation#select` flattening Array arguments (`column_names - [...]`).
//! 6. `Arel::Nodes::OuterJoin` / `InnerJoin` / `On`, `Arel::Table#join`,
//!    `Arel::SelectManager#join`/`#on`/`#join_sources`, and `Relation#joins(join_sources)`.
//! 7. Source-gem `EachValidator` / `validates_with` retention across `source_gem_shake`,
//!    sibling model propagation in `survey_assoc_class_methods` for dynamic relations,
//!    and private-method / nil-guarded class-object provenance for Module queries.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

use std::process::Command;

use roundhouse::project::BuildTarget;

#[test]
fn multiple_test_case_setups_and_integration_test_callbacks_run_in_order() {
    let app = emit_and_run::real_blog()
        .write(
            "app/models/setup_log.rb",
            r#"class SetupLog
  @events = []

  def self.record(event)
    @events << event
  end

  def self.events
    @events
  end

  def self.reset!
    @events = []
  end
end
"#,
        )
        .write(
            "test/test_helper.rb",
            r#"require_relative "../config/environment"
require "rails/test_help"

class ActiveSupport::TestCase
  setup do
    SetupLog.record(:case_setup_1)
  end

  setup do
    SetupLog.record(:case_setup_2_start)
    next if true
    SetupLog.record(:case_setup_2_skipped)
  end

  setup do
    SetupLog.record(:case_setup_3)
  end

  teardown do
    SetupLog.record(:case_teardown_1)
  end
end

class ActionDispatch::IntegrationTest
  setup do
    SetupLog.record(:integration_setup)
  end

  teardown do
    SetupLog.record(:integration_teardown)
  end
end
"#,
        )
        .write(
            "test/models/setup_order_test.rb",
            r#"require "test_helper"

class SetupOrderTest < ActiveSupport::TestCase
  setup do
    SetupLog.record(:model_own_setup)
  end

  test "runs all TestCase setups without IntegrationTest setup" do
    assert_equal [:case_setup_1, :case_setup_2_start, :case_setup_3, :model_own_setup], SetupLog.events
  end
end
"#,
        )
        .write(
            "test/controllers/integration_setup_order_test.rb",
            r#"require "test_helper"

class BaseIntegrationTest < ActionDispatch::IntegrationTest
end

class IntegrationSetupOrderTest < BaseIntegrationTest
  setup do
    SetupLog.record(:integration_own_setup)
  end

  teardown do
    SetupLog.record(:integration_own_teardown)
  end

  test "runs TestCase setups then IntegrationTest setup then own setup and teardown once" do
    assert_equal [:case_setup_1, :case_setup_2_start, :case_setup_3, :integration_setup, :integration_own_setup], SetupLog.events
  end
end
"#,
        );

    let (emitted, errors) = app.emit(BuildTarget::Ruby);
    assert!(errors.is_empty(), "emit errors: {errors:#?}");

    let check = r#"
$LOAD_PATH.unshift(File.expand_path("test", Dir.pwd))
require_relative "test/test_helper"

model_file = Dir.glob("test/**/*setup_order_test.rb").find { |f| !f.include?("integration") }
int_file = Dir.glob("test/**/*integration_setup_order_test.rb").first
raise "missing emitted test files: #{Dir.glob('test/**/*.rb').inspect}" unless model_file && int_file

out = []
SetupLog.reset!
require File.expand_path(model_file)
out << SetupLog.events.dup

SetupLog.reset!
require File.expand_path(int_file)
out << SetupLog.events.dup

want_model = [:case_setup_1, :case_setup_2_start, :case_setup_3, :model_own_setup, :case_teardown_1]
want_int = [:case_setup_1, :case_setup_2_start, :case_setup_3, :integration_setup, :integration_own_setup, :integration_own_teardown, :integration_teardown, :case_teardown_1]
raise "model order wrong: #{out[0].inspect}" unless out[0] == want_model
raise "integration order wrong: #{out[1].inspect}" unless out[1] == want_int
puts "setup_order_ok"
"#;
    let output = Command::new("ruby")
        .current_dir(&*emitted)
        .args(["-e", check])
        .output()
        .expect("run ruby");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("setup_order_ok"),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

#[test]
fn view_component_tag_helper_not_rewritten_to_method_missing() {
    let app = emit_and_run::real_blog()
        .write(
            "app/models/base_ui_component.rb",
            r#"class BaseUiComponent
  include ActionView::Helpers::TagHelper

  def method_missing(name, *args, &block)
    raise NoMethodError, "unexpected method_missing(#{name.inspect})"
  end

  def respond_to_missing?(_name, _include_private = false)
    false
  end
end
"#,
        )
        .write(
            "app/models/badge_component.rb",
            r#"class BadgeComponent < BaseUiComponent
  def initialize(label)
    @label = label
  end

  def call
    tag.span(@label, class: "badge")
  end
end
"#,
        );

    let run = app.run_ruby(
        r#"
html = BadgeComponent.new("Beta").call.to_s
raise "unexpected badge html: #{html.inspect}" unless html == %(<span class="badge">Beta</span>)
puts "badge_ok"
"#,
    );
    run.assert_passes();
    assert!(run.stdout.contains("badge_ok"), "{}", run.stdout);
}

#[test]
fn encrypted_json_attribute_with_default_changed_override_select_array_arel_outer_join_and_sibling_scope() {
    let schema = r#"
ActiveRecord::Schema[8.1].define(version: 2026_01_01_000001) do
  create_table "articles", force: :cascade do |t|
    t.string "title", null: false
    t.text "body"
    t.string "public_key"
    t.text "answers"
    t.text "pending_answers"
    t.text "det_metadata"
    t.text "metadata"
    t.text "settings"
    t.datetime "created_at", null: false
    t.datetime "updated_at", null: false
  end

  create_table "comments", force: :cascade do |t|
    t.integer "article_id", null: false
    t.string "author", null: false
    t.string "public_key"
    t.datetime "created_at", null: false
    t.datetime "updated_at", null: false
  end
end
"#;

    let app = emit_and_run::empty_app()
        .write("db/schema.rb", schema)
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write(
            "config/initializers/encryption.rb",
            r#"ActiveRecord::Encryption.configure(
  primary_key: "0123456789abcdef0123456789abcdef",
  deterministic_key: "abcdef0123456789abcdef0123456789",
  key_derivation_salt: "fedcba9876543210fedcba9876543210"
)
"#,
        )
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n",
        )
        .write(
            "app/models/concerns/public_lookup.rb",
            r#"module PublicLookup
  extend ActiveSupport::Concern

  class_methods do
    def find_public!(key)
      find_by!(public_key: key)
    end
  end
end
"#,
        )
        .write(
            "app/models/article.rb",
            r#"class Article < ApplicationRecord
  include PublicLookup

  has_many :comments

  attribute :answers, :json, default: -> { {} }
  attribute :pending_answers, :json
  attribute :det_metadata, :json
  attribute :metadata, :json
  attribute :settings, :json, default: -> { {} }
  encrypts :answers, :pending_answers
  encrypts :det_metadata, deterministic: true

  # Domain method overriding 0-arg AR#changed? with a 1-arg signature.
  def changed?(pair)
    pair[0] != pair[1]
  end

  def merge_answers(extra)
    self.answers = answers.merge(extra)
  end

  def self.with_comment_outer_join
    articles = arel_table
    comments = Comment.arel_table
    join = articles
      .join(comments, Arel::Nodes::OuterJoin)
      .on(comments[:article_id].eq(articles[:id]))
      .join_sources
    joins(join)
  end

  def self.without_body
    select(column_names - ["body"])
  end
end
"#,
        )
        .write(
            "app/models/comment.rb",
            r#"class Comment < ApplicationRecord
  include PublicLookup

  belongs_to :article
end
"#,
        )
        .write(
            "app/models/dynamic_scope_caller.rb",
            r#"class DynamicScopeCaller
  def self.article_lookup(key)
    Article.where(title: "Alpha").find_public!(key)
  end

  def self.dynamic_lookup(rel, key)
    rel.find_public!(key)
  end
end
"#,
        );

    let run = app.run_ruby(
        r#"
a = Article.new(title: "Alpha", body: "secret body", public_key: "art-1")
raise "default answers not Hash: #{a.answers.inspect}" unless a.answers == {}
raise "default pending_answers not nil: #{a.pending_answers.inspect}" unless a.pending_answers.nil?
a.merge_answers("q1" => 5)
a.pending_answers = { "q2" => 3 }
a.det_metadata = "secret-text"
a.metadata = { "a" => 1 }
a.settings = { "s" => 2 }
a.save!

reloaded = Article.find(a.id)
raise "reloaded answers mismatch: #{reloaded.answers.inspect}" unless reloaded.answers == { "q1" => 5 }
raise "reloaded pending mismatch: #{reloaded.pending_answers.inspect}" unless reloaded.pending_answers == { "q2" => 3 }
raise "reloaded det_metadata mismatch: #{reloaded.det_metadata.inspect}" unless reloaded.det_metadata == "secret-text"
raise "reloaded metadata mismatch: #{reloaded.metadata.inspect}" unless reloaded.metadata == { "a" => 1 }
raise "reloaded settings mismatch: #{reloaded.settings.inspect}" unless reloaded.settings == { "s" => 2 }
raise "custom changed?(pair) broken" unless reloaded.changed?([1, 2]) && !reloaded.changed?([1, 1])

# Both encrypted and unencrypted `attribute :col, :json` over text columns decode in `pluck`,
# and `where` encodes both scalar and Hash values (including deterministic encrypted JSON).
plucked_answers = Article.where(id: a.id).pluck(:answers)
raise "plucked encrypted answers not decoded Hash: #{plucked_answers.inspect}" unless plucked_answers == [{ "q1" => 5 }]
plucked_pending = Article.where(id: a.id).pluck(:pending_answers)
raise "plucked encrypted pending_answers not decoded Hash: #{plucked_pending.inspect}" unless plucked_pending == [{ "q2" => 3 }]
plucked_det = Article.where(id: a.id).pluck(:det_metadata)
raise "plucked deterministic encrypted det_metadata mismatch: #{plucked_det.inspect}" unless plucked_det == ["secret-text"]
where_det = Article.where(det_metadata: "secret-text").pluck(:id)
raise "where(det_metadata: String) failed: #{where_det.inspect}" unless where_det == [a.id]
plucked_meta = Article.where(id: a.id).pluck(:metadata)
raise "plucked metadata not decoded Hash: #{plucked_meta.inspect}" unless plucked_meta == [{ "a" => 1 }]
plucked_settings = Article.where(id: a.id).pluck(:settings)
raise "plucked settings not decoded Hash: #{plucked_settings.inspect}" unless plucked_settings == [{ "s" => 2 }]
where_meta = Article.where(metadata: { "a" => 1 }).pluck(:id)
raise "where(metadata: Hash) failed: #{where_meta.inspect}" unless where_meta == [a.id]
where_settings = Article.where(settings: { "s" => 2 }).pluck(:id)
raise "where(settings: Hash) failed: #{where_settings.inspect}" unless where_settings == [a.id]

scalar = Article.create!(title: "Scalar", metadata: "text", settings: "text", public_key: "art-scalar")
raise "where(metadata: String) failed" unless Article.where(metadata: "text").count == 1
raise "where(settings: String) failed" unless Article.where(settings: "text").count == 1
raise "where(metadata: Array) failed" unless Article.where(metadata: ["text", { "a" => 1 }]).count == 2
raise "pluck scalar metadata failed" unless Article.where(id: scalar.id).pluck(:metadata) == ["text"]
raise "pluck scalar settings failed" unless Article.where(id: scalar.id).pluck(:settings) == ["text"]
scalar.destroy!

# Default persists on save without reading first, and updates work despite overridden changed?(pair).
b = Article.create!(title: "Beta", public_key: "art-2")
raise "persisted default mismatch: #{Article.find(b.id).answers.inspect}" unless Article.find(b.id).answers == {}
raise "pluck persisted default + nil mismatch" unless Article.where(id: b.id).pluck(:answers, :pending_answers) == [[{}, nil]]
b.update!(title: "Beta2")
raise "update failed" unless Article.find(b.id).title == "Beta2"

# Array argument in Relation#select
rows = Article.without_body.order(:id).to_a
raise "select array count wrong: #{rows.length}" unless rows.length == 2
raise "select array title wrong: #{rows.map(&:title).inspect}" unless rows.map(&:title) == ["Alpha", "Beta2"]

# Arel::Nodes::OuterJoin + join_sources + Relation#joins
c = Comment.create!(article_id: a.id, author: "Ada", public_key: "com-1")
joined_ids = Article.with_comment_outer_join.order(:id).map(&:id)
raise "outer join dropped unmatched article: #{joined_ids.inspect}" unless joined_ids == [a.id, b.id]

# SelectManager#join / #on / #to_sql
mgr = Article.arel_table.project(Article.arel_table[:id])
  .join(Comment.arel_table, Arel::Nodes::OuterJoin)
  .on(Comment.arel_table[:article_id].eq(Article.arel_table[:id]))
raise "SelectManager join sql wrong: #{mgr.to_sql}" unless mgr.to_sql.include?("LEFT OUTER JOIN") && mgr.to_sql.include?("ON")

# Sibling model propagation for dynamic relation calling find_public!
found_a = DynamicScopeCaller.article_lookup("art-1")
found_c = DynamicScopeCaller.dynamic_lookup(Comment.where(author: "Ada"), "com-1")
raise "article lookup wrong" unless found_a.id == a.id
raise "sibling dynamic lookup wrong" unless found_c.id == c.id

puts "wave7_runtime_ok"
"#,
    );
    run.assert_passes();
    assert!(run.stdout.contains("wave7_runtime_ok"), "{}", run.stdout);
}

#[test]
fn private_class_object_provenance_and_source_gem_each_validator() {
    let app = emit_and_run::real_blog()
        .write(
            "app/models/article.rb",
            r#"class Article < ApplicationRecord
  NOTIFIED = true
  HIDDEN = %i[secret].freeze
  has_many :comments
end
"#,
        )
        .write(
            "app/models/comment.rb",
            r#"class Comment < ApplicationRecord
  HIDDEN = %i[internal].freeze
  belongs_to :article
end
"#,
        )
        .write(
            "app/models/class_inspector.rb",
            r#"class ClassInspector
  KIND_MAP = { "article" => "Article" }.freeze

  def initialize(kind)
    @kind = kind
  end

  def summary
    out = []
    out << hidden_for(Article)
    klass = Comment
    out << hidden_for(klass)
    out << detail_hidden
    out << child_hidden
    out << notifies?
    out
  end

  private

  def detail_class
    @detail_class ||= KIND_MAP.filter_map do |k, name|
      c = name.safe_constantize
      [k, c] if c
    end.to_h[@kind]
  end

  def detail_hidden
    return [] if detail_class.nil?
    hidden_for(detail_class)
  end

  def child_hidden
    return [] if detail_class.nil?
    detail_class.reflect_on_all_associations(:has_many).flat_map do |assoc|
      child = assoc.klass
      hidden_for(child)
    end
  end

  def notifies?
    return false if detail_class.nil?
    detail_class.const_defined?(:NOTIFIED, false) && detail_class::NOTIFIED
  end

  def hidden_for(klass)
    klass.const_defined?(:HIDDEN, false) ? klass::HIDDEN.map(&:to_s) : []
  end
end
"#,
        );

    let run = app.run_ruby(
        r#"
got = ClassInspector.new("article").summary
want = [["secret"], ["internal"], ["secret"], ["internal"], true]
raise "summary mismatch: #{got.inspect}" unless got == want
puts "provenance_ok"
"#,
    );
    run.assert_passes();
    assert!(run.stdout.contains("provenance_ok"), "{}", run.stdout);
}

#[test]
fn source_gem_each_validator_survives_tree_shake() {
    let app = emit_and_run::real_blog()
        .write(
            "Gemfile",
            "source \"https://rubygems.org\"\ngem \"sample_validator\", path: \"vendor/gems/sample_validator\"\n",
        )
        .write(
            "Gemfile.lock",
            "PATH\n  remote: vendor/gems/sample_validator\n  specs:\n    sample_validator (0.1.0)\n\nPLATFORMS\n  ruby\n\nDEPENDENCIES\n  sample_validator!\n",
        )
        .write(
            "vendor/gems/sample_validator/sample_validator.gemspec",
            r#"Gem::Specification.new do |s|
  s.name = "sample_validator"
  s.version = "0.1.0"
  s.summary = "Sample validator gem"
  s.authors = ["Test"]
  s.files = ["lib/sample_validator.rb", "lib/sample_validator/slug_validator.rb"]
  s.require_paths = ["lib"]
end
"#,
        )
        .write(
            "vendor/gems/sample_validator/lib/sample_validator.rb",
            "require_relative \"sample_validator/slug_validator\"\n",
        )
        .write(
            "vendor/gems/sample_validator/lib/sample_validator/slug_validator.rb",
            r#"module SampleValidator
  class SlugValidator < ActiveModel::EachValidator
    def validate_each(record, attribute, value)
      if value.to_s.include?("bad")
        record.errors.add(attribute, "is invalid")
      end
    end
  end
end
"#,
        )
        .write(
            "app/models/article.rb",
            r#"class Article < ApplicationRecord
  has_many :comments, dependent: :destroy
  validates :title, "sample_validator/slug": true
end
"#,
        );

    let run = app.run_ruby(
        r#"
bad = Article.new(title: "bad-title")
raise "expected invalid" if bad.valid?
good = Article.new(title: "good-title")
raise "expected valid: #{good.errors.full_messages.inspect}" unless good.valid?
puts "gem_validator_ok"
"#,
    );
    run.assert_passes();
    assert!(run.stdout.contains("gem_validator_ok"), "{}", run.stdout);
}
