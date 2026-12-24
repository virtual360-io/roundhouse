//! Regressions for:
//! 1. Fixture calls inside test helper parameter defaults (`def make_note(author: people(:alice))`).
//! 2. Nested classes inside test support classes (`class FakeService; class Connection; end; end`)
//!    emitted as `class FakeService` rather than `module FakeService`.
//! 3. `config.after_initialize` callbacks running in `test/test_helper.rb` (including
//!    configuring `ActiveRecord::Encryption` in test env).
//! 4. `ActiveRecord::Base.set_callback` / `skip_callback` dynamic callbacks.
//! 5. Four-argument `assert_select(dom, selector, sub, opts)` and `ActionView::TestCase#safe_join`.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

const SCHEMA: &str = r#"ActiveRecord::Schema[8.1].define(version: 1) do
  create_table "people", force: :cascade do |t|
    t.string "name", null: false
  end
  create_table "secrets", force: :cascade do |t|
    t.integer "person_id", null: false
    t.string "label", null: false
    t.text "token"
  end
end
"#;

const ENCRYPTION_INIT: &str = r##"Rails.application.config.after_initialize do
  if Rails.env.local?
    ActiveRecord::Encryption.configure(
      primary_key: "0123456789abcdef0123456789abcdef",
      deterministic_key: "abcdef0123456789abcdef0123456789",
      key_derivation_salt: "fedcba9876543210fedcba9876543210",
    )
    BootPingJob.perform_later
  end
end
"##;

const BOOT_PING_JOB_RB: &str = r#"class BootPingJob < ApplicationJob
  def self.runs
    @runs ||= 0
  end

  def self.record!
    @runs = runs + 1
  end

  def perform
    self.class.record!
  end
end
"#;

const PERSON_RB: &str = r#"class Person < ApplicationRecord
  has_many :secrets
  validates :name, presence: true
end
"#;

const SECRET_RB: &str = r##"class Secret < ApplicationRecord
  belongs_to :person
  encrypts :token
  validates :label, presence: true
  after_initialize :stamp_init
  before_save :strip_label
  before_save :tag_label
  after_commit :record_create_commit, on: :create

  attr_reader :stamped_count

  def self.create_commits
    @create_commits ||= []
  end

  def stamp_init
    @stamped_count = (@stamped_count || 0) + 1
  end

  def tag_label
    self.label = "#{label}!"
  end

  def record_create_commit
    self.class.create_commits << label
  end

  private

  def strip_label
    self.label = label.to_s.strip
  end
end
"##;

const TEST_HELPER_RB: &str = r#"ENV["RAILS_ENV"] ||= "test"
require_relative "../config/environment"
require "rails/test_help"
require_relative "support/sample_helpers"
require_relative "support/fake_service"

module ActiveSupport
  class TestCase
    include SampleHelpers
    fixtures :all
  end
end
"#;

const SAMPLE_HELPERS_RB: &str = r#"module SampleHelpers
  def create_secret_for(label: "api", person: people(:alice), token: "tok-123")
    Secret.create!(person: person, label: label, token: token)
  end
end
"#;

const FAKE_SERVICE_RB: &str = r#"class FakeService
  attr_reader :host

  def initialize(host)
    @host = host
  end

  def connect
    Connection.new(self).describe
  end

  class Connection
    def initialize(service)
      @service = service
    end

    def describe
      "conn:#{@service.host}"
    end
  end
end
"#;

const MODEL_TEST_RB: &str = r#"require "test_helper"

class SecretSuiteTest < ActiveSupport::TestCase
  test "helper default fixture arg, nested support class, after_initialize encryption, and dynamic callbacks work" do
    # 1. Fixture call in helper param default + 3. after_initialize configured encryption
    # and ran boot jobs BEFORE ActiveJob.enqueue_without_running held them.
    assert_equal 1, BootPingJob.runs
    s = create_secret_for(label: "first", token: "my-secret-val")
    assert_equal "Alice", s.person.name
    assert_equal "my-secret-val", Secret.find(s.id).token

    # 2. Nested class under support class loads without TypeError
    assert_equal "conn:api.local", FakeService.new("api.local").connect

    # 4. Dynamic set_callback and skip_callback on ActiveRecord::Base (runtime + compiled callbacks)
    # Appended set_callback runs AFTER compiled before_save callbacks; prepend: true runs BEFORE them.
    events = []
    cb = ->(rec) { events << [:after, rec.label] }
    pre_cb = ->(rec) { events << [:before, rec.label] }
    Secret.set_callback(:save, :before, cb)
    Secret.set_callback(:save, :before, pre_cb, prepend: true)
    begin
      tagged = create_secret_for(label: "  hooked  ")
      assert_equal "hooked!", tagged.label
    ensure
      Secret.skip_callback(:save, :before, cb)
      Secret.skip_callback(:save, :before, pre_cb)
    end
    create_secret_for(label: "unhooked")
    assert_equal [ [:before, "  hooked  "], [:after, "hooked!"] ], events

    # skip_callback(:initialize, :after, :stamp_init) suppresses constructor, hydration, select, and dup
    # while preserving explicit record.stamp_init calls.
    Secret.skip_callback(:initialize, :after, :stamp_init)
    begin
      fresh = Secret.new(label: "fresh")
      assert_nil fresh.stamped_count
      loaded = Secret.find(s.id)
      assert_nil loaded.stamped_count
      selected = Secret.select(:id, :label).where(id: s.id).first
      assert_nil selected.stamped_count
      copied = loaded.dup
      assert_nil copied.stamped_count
      loaded.stamp_init
      assert_equal 1, loaded.stamped_count
    ensure
      Secret.set_callback(:initialize, :after, :stamp_init)
    end
    assert_equal 1, Secret.find(s.id).stamped_count

    # skip_callback(:commit, :after, :record_create_commit) suppresses compiled after_commit(..., on: :create)
    Secret.create_commits.clear
    Secret.skip_callback(:commit, :after, :record_create_commit)
    begin
      create_secret_for(label: "silent_commit")
      assert_equal [], Secret.create_commits
    ensure
      Secret.set_callback(:commit, :after, :record_create_commit)
    end
    create_secret_for(label: "audible_commit")
    assert_equal [ "audible_commit!" ], Secret.create_commits

    Secret.skip_callback(:save, :before, :tag_label)
    begin
      untagged = create_secret_for(label: "  raw  ")
      assert_equal "raw", untagged.label
      untagged.tag_label
      assert_equal "raw!", untagged.label
    ensure
      Secret.set_callback(:save, :before, :tag_label)
    end
    retagged = create_secret_for(label: "again")
    assert_equal "again!", retagged.label
    assert_raises(ArgumentError) { Secret.skip_callback(:save, :before, :never_defined_cb) }
    assert_nil Secret.skip_callback(:save, :before, :never_defined_cb, raise: false)
  end
end
"#;

const HELPER_TEST_RB: &str = r#"require "test_helper"

class HtmlRootBox
  def initialize(html)
    @html = html
  end

  def to_s
    @html.to_s
  end
end

class MarkupHelperTest < ActionView::TestCase
  test "4-arg assert_select and safe_join work" do
    html = safe_join([ "<svg aria-label=\"Brand Logo\"></svg>".html_safe, "<p data-n=\"42\">ok</p>".html_safe ])
    doc = HtmlRootBox.new(html)
    assert_select doc, "svg[aria-label=?]", "Brand Logo", count: 1
    assert_select doc, "svg[aria-label=?]", "Missing", count: 0
    assert_select doc, "p[data-n=?]", 42, count: 1
    assert_select doc, "p[data-n=?]", 99, count: 0
  end
end
"#;

#[test]
fn test_fixtures_defaults_nested_classes_after_init_and_callbacks_pass() {
    emit_and_run::empty_app()
        .write("db/schema.rb", SCHEMA)
        .write("config/initializers/active_record_encryption.rb", ENCRYPTION_INIT)
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/person.rb", PERSON_RB)
        .write("app/models/secret.rb", SECRET_RB)
        .write("app/jobs/application_job.rb", "class ApplicationJob < ActiveJob::Base\nend\n")
        .write("app/jobs/boot_ping_job.rb", BOOT_PING_JOB_RB)
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write("test/fixtures/people.yml", "alice:\n  name: Alice\n")
        .write("test/test_helper.rb", TEST_HELPER_RB)
        .write("test/support/sample_helpers.rb", SAMPLE_HELPERS_RB)
        .write("test/support/fake_service.rb", FAKE_SERVICE_RB)
        .write("test/models/secret_suite_test.rb", MODEL_TEST_RB)
        .write("test/helpers/markup_helper_test.rb", HELPER_TEST_RB)
        .run_tests(&["test/models/secret_suite_test.rb", "test/helpers/markup_helper_test.rb"])
        .assert_passes();
}
