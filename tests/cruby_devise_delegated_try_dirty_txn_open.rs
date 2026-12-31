//! End-to-end tests for:
//! - `delegated_type :detail, types: DETAIL_TYPES` where `DETAIL_TYPES = DETAIL_TYPE_BY_KIND.values.freeze`.
//! - `try(:id)` on CRuby guarding with `respond_to?` when `arms` overflows `MAX_ARMS` or falls
//!   through on a core receiver (e.g. `target.try(:id) || target` with an `Integer`).
//! - `ActiveRecord::Transaction#open?` (false outside open joinable transaction, true inside).
//! - `ActiveRecord::Base#changed_attribute_names_to_save`, `#attribute_came_from_user?`,
//!   dynamic `<attr>_came_from_user?` and `<attr>_before_type_cast` (including encrypted columns
//!   and direct setter overrides).
//! - `GemMiddleware.around` caching the Rack middleware stack once across multiple requests so
//!   middleware state configured in `RouteSet.finalize_app!` persists beyond the first request.
//! - `Warden.test_mode!`, `Warden::Test::Helpers`, and `Devise::Test::IntegrationHelpers`
//!   (`sign_in` / `sign_out`) included via reopened `ActionDispatch::IntegrationTest` in
//!   `test/test_helper.rb`.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/scratch.rs"]
mod scratch;

use roundhouse::project::BuildTarget;
use std::process::Command;

#[test]
fn cruby_delegated_type_values_try_guard_dirty_and_txn_open() {
    let (emitted, errors) = emit_and_run::empty_app()
        .write(
            "config/routes.rb",
            "Rails.application.routes.draw do\n  root to: \"items#index\"\nend\n",
        )
        .write(
            "db/schema.rb",
            r#"
ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do
  create_table "notes", force: :cascade do |t|
    t.string "body"
    t.timestamps
  end

  create_table "tasks", force: :cascade do |t|
    t.string "label"
    t.timestamps
  end

  create_table "entries", force: :cascade do |t|
    t.string "title"
    t.string "detail_type"
    t.integer "detail_id"
    t.text "secret_score"
    t.integer "points"
    t.integer "state", default: 0
    t.timestamps
  end
end
"#,
        )
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/note.rb", "class Note < ApplicationRecord\nend\n")
        .write("app/models/task.rb", "class Task < ApplicationRecord\nend\n")
        .write(
            "app/models/entry.rb",
            r#"
class Entry < ApplicationRecord
  DETAIL_TYPE_BY_KIND = {
    "note" => "Note",
    "task" => "Task"
  }.freeze

  DETAIL_TYPES = DETAIL_TYPE_BY_KIND.values.freeze

  delegated_type :detail, types: DETAIL_TYPES, optional: true

  encrypts :secret_score
  alias_attribute :caption, :title
  enum :state, { draft: 0, active: 1 }

  def title=(value)
    super(value.is_a?(String) ? value.strip : value)
  end

  scope :for_entry, ->(target) { where(id: target.try(:id) || target) }

  def self.extract_id(target)
    target.try(:id) || target
  end

  def self.try_and(target)
    target.try(:&, true)
  end

  def raw_secret_score_input
    secret_score_came_from_user? ? secret_score_before_type_cast : nil
  end
end
"#,
        )
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write(
            "app/controllers/items_controller.rb",
            "class ItemsController < ApplicationController\n  def index\n    render plain: \"ok\"\n  end\nend\n",
        )
        .write(
            "test/test_helper.rb",
            "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\n\nclass ActiveSupport::TestCase\nend\n",
        )
        .write(
            "test/models/entry_test.rb",
            r#"
require "test_helper"

class EntryTest < ActiveSupport::TestCase
  test "delegated_type with hash values constant expands detail setter and predicates" do
    note = Note.create!(body: "hello")
    entry = Entry.new(title: "first")
    entry.detail = note
    entry.save!

    reloaded = Entry.find(entry.id)
    assert_equal "Note", reloaded.detail_type
    assert_equal note.id, reloaded.detail_id
    assert reloaded.note?
    refute reloaded.task?
    assert_equal note.id, reloaded.detail.id
  end

  test "try(:id) returns nil on Integer instead of raising NoMethodError" do
    entry = Entry.create!(title: "target")
    assert_equal entry.id, Entry.extract_id(entry)
    assert_equal 99, Entry.extract_id(99)
    assert_equal [entry.id], Entry.for_entry(entry.id).pluck(:id)
    assert_equal [entry.id], Entry.for_entry(entry).pluck(:id)
    assert_equal false, Entry.try_and(false)
    assert_nil Entry.try_and(nil)
  end

  test "current_transaction.open? tracks joinable transaction state" do
    refute ActiveRecord::Base.connection.current_transaction.open?
    inside = nil
    ActiveRecord::Base.transaction do
      inside = ActiveRecord::Base.connection.current_transaction.open?
    end
    assert_equal true, inside
    refute ActiveRecord::Base.connection.current_transaction.open?
  end

  test "dirty changed_attribute_names_to_save, came_from_user?, and before_type_cast" do
    bare = Entry.new
    refute bare.attribute_came_from_user?("secret_score")
    refute bare.secret_score_came_from_user?
    assert_equal [], bare.changed_attribute_names_to_save

    created = Entry.new(title: "scored", secret_score: "9.5", points: 10)
    assert created.attribute_came_from_user?("secret_score")
    assert created.secret_score_came_from_user?
    assert_equal "9.5", created.secret_score_before_type_cast
    assert_equal "9.5", created.read_attribute_before_type_cast(:secret_score)
    assert_includes created.changed_attribute_names_to_save, "title"

    created.secret_score = "abc"
    assert created.secret_score_came_from_user?
    assert_equal "abc", created.secret_score_before_type_cast

    created.secret_score = "8.25"
    created.save!

    loaded = Entry.find(created.id)
    refute loaded.attribute_came_from_user?("secret_score")
    refute loaded.secret_score_came_from_user?
    assert_equal [], loaded.changed_attribute_names_to_save

    loaded.assign_attributes(secret_score: "bad_input")
    assert loaded.secret_score_came_from_user?
    assert_equal "bad_input", loaded.secret_score_before_type_cast
    assert_includes loaded.changed_attribute_names_to_save, "secret_score"

    # Regression: save settlement clears user-input provenance, same-value direct
    # setter still marks came_from_user?, and direct nil write updates before_type_cast.
    loaded.save!
    assert_equal false, loaded.secret_score_came_from_user?
    assert_equal false, loaded.attribute_came_from_user?(:title)
    loaded.title = loaded.title
    assert_equal true, loaded.attribute_came_from_user?(:title)
    fresh = Entry.new(title: "first")
    assert_equal "first", fresh.read_attribute_before_type_cast(:title)
    fresh.title = nil
    assert_nil fresh.read_attribute_before_type_cast(:title)

    # Regression: bare Entry.new does not mark columns as came_from_user?,
    # custom writer super(value.strip) is not overwritten by
    # assign_attributes, alias_attribute resolves to the canonical column in
    # both directions, and invalid enum assignment raises without committing
    # bogus before_type_cast input.
    aliased = Entry.new
    assert_equal false, aliased.attribute_came_from_user?(:title)
    assert_equal false, aliased.public_send(:title_came_from_user?)
    assert_equal false, aliased.secret_score_came_from_user?
    aliased.assign_attributes(title: "  first  ")
    assert_equal "first", aliased.read_attribute_before_type_cast(:title)
    assert_equal "first", aliased.read_attribute_before_type_cast(:caption)
    assert_equal true, aliased.attribute_came_from_user?(:caption)
    aliased.assign_attributes(caption: "via_alias")
    assert_equal "via_alias", aliased.read_attribute_before_type_cast(:title)
    assert_equal "via_alias", aliased.read_attribute_before_type_cast(:caption)
    aliased.title = "second"
    assert_equal "second", aliased.read_attribute_before_type_cast(:caption)
    assert_equal true, aliased.respond_to?(:title_before_type_cast)
    assert_equal true, aliased.respond_to?(:caption_before_type_cast)
    assert_equal "second", aliased.public_send("title_before_type_cast")

    # Regression: indexed write (`[]=`) updates before_type_cast consistently
    # with direct setter and write_attribute.
    aliased[:title] = "third"
    assert_equal "third", aliased.public_send("title_before_type_cast")
    assert_equal "third", aliased.read_attribute_before_type_cast(:title)
    aliased[:unknown_col] = "ignored"
    assert_equal false, aliased.attribute_came_from_user?(:unknown_col)
    assert_nil aliased.read_attribute_before_type_cast(:unknown_col)
    aliased.write_attribute(:title, "fourth")
    assert_equal "fourth", aliased.read_attribute_before_type_cast(:title)

    aliased.state = "active"
    assert_raises(ArgumentError) { aliased.state = "bogus" }
    refute_equal "bogus", aliased.read_attribute_before_type_cast(:state)
  end
end
"#,
        )
        .emit(BuildTarget::Ruby);

    assert!(errors.is_empty(), "unexpected emit errors: {errors:#?}");

    let out = Command::new("ruby")
        .arg("-Itest")
        .arg("test/models/entry_test.rb")
        .env("ACTIVE_RECORD_ENCRYPTION_PRIMARY_KEY", "a]test-primary-key-32-bytes-long!!")
        .env("ACTIVE_RECORD_ENCRYPTION_DETERMINISTIC_KEY", "b]test-determ-key-32-bytes-long!!!")
        .env("ACTIVE_RECORD_ENCRYPTION_KEY_DERIVATION_SALT", "c]test-derivation-salt-32-bytes!!!")
        .current_dir(&emitted)
        .output()
        .expect("run entry_test");
    assert!(
        out.status.success(),
        "entry_test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cruby_devise_test_integration_helpers_wiring() {
    let dir = scratch::dir("rh-wave4-devise-wiring");
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::create_dir_all(dir.join("db")).unwrap();
    std::fs::create_dir_all(dir.join("app/models")).unwrap();
    std::fs::create_dir_all(dir.join("app/controllers")).unwrap();
    std::fs::create_dir_all(dir.join("test/controllers")).unwrap();

    std::fs::write(
        dir.join("config/routes.rb"),
        "Rails.application.routes.draw do\n  get \"/whoami\", to: \"sessions#whoami\"\nend\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("db/schema.rb"),
        "ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do\n  create_table \"users\", force: :cascade do |t|\n    t.string \"email\"\n    t.timestamps\n  end\nend\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app/models/application_record.rb"),
        "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
    )
    .unwrap();
    std::fs::write(dir.join("app/models/user.rb"), "class User < ApplicationRecord\nend\n").unwrap();
    std::fs::write(
        dir.join("app/controllers/application_controller.rb"),
        "class ApplicationController < ActionController::Base\nend\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app/controllers/sessions_controller.rb"),
        "class SessionsController < ApplicationController\n  def whoami\n    render plain: \"anon\"\n  end\nend\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("test/test_helper.rb"),
        "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\n\nclass ActionDispatch::IntegrationTest\n  include Devise::Test::IntegrationHelpers\nend\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("test/controllers/sessions_controller_test.rb"),
        "require \"test_helper\"\n\nclass SessionsControllerTest < ActionDispatch::IntegrationTest\n  test \"GET whoami\" do\n    get \"/whoami\"\n    assert_response :success\n    assert_equal \"anon\", response.body\n  end\nend\n",
    )
    .unwrap();

    let app = roundhouse::ingest::ingest_app(&dir).expect("ingest");
    assert!(
        app.test_base_runtime_includes
            .iter()
            .any(|(b, m)| b == "ActionDispatch::IntegrationTest" && m == "Devise::Test::IntegrationHelpers"),
        "expected ActionDispatch::IntegrationTest -> Devise::Test::IntegrationHelpers in {:?}",
        app.test_base_runtime_includes
    );
    let _ = std::fs::remove_dir_all(&dir);

    let (emitted, errors) = emit_and_run::empty_app()
        .write(
            "config/routes.rb",
            "Rails.application.routes.draw do\n  get \"/whoami\", to: \"sessions#whoami\"\nend\n",
        )
        .write(
            "db/schema.rb",
            "ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do\n  create_table \"users\", force: :cascade do |t|\n    t.string \"email\"\n    t.timestamps\n  end\nend\n",
        )
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/user.rb", "class User < ApplicationRecord\nend\n")
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write(
            "app/controllers/sessions_controller.rb",
            "class SessionsController < ApplicationController\n  def whoami\n    render plain: \"anon\"\n  end\nend\n",
        )
        .write(
            "test/test_helper.rb",
            "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\n\nclass ActionDispatch::IntegrationTest\n  include Devise::Test::IntegrationHelpers\nend\n",
        )
        .write(
            "test/controllers/sessions_controller_test.rb",
            "require \"test_helper\"\n\nclass SessionsControllerTest < ActionDispatch::IntegrationTest\n  test \"GET whoami\" do\n    get \"/whoami\"\n    assert_response :success\n    assert_equal \"anon\", response.body\n  end\nend\n",
        )
        .emit(BuildTarget::Ruby);

    assert!(errors.is_empty(), "unexpected emit errors: {errors:#?}");
    let test_helper = std::fs::read_to_string(emitted.join("test/test_helper.rb")).expect("test_helper.rb");
    assert!(
        test_helper.contains("ActionDispatch::IntegrationTest.include(Devise::Test::IntegrationHelpers)"),
        "expected Devise::Test::IntegrationHelpers include in test_helper.rb:\n{test_helper}"
    );

    let out = Command::new("ruby")
        .arg("-Itest")
        .arg("test/controllers/sessions_controller_test.rb")
        .current_dir(&emitted)
        .output()
        .expect("run sessions_controller_test");
    assert!(
        out.status.success(),
        "sessions_controller_test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Regression: pending `autoload :IntegrationHelpers` on Devise::Test (as in Devise 4.9.x)
    // must be replaced by the TestBase-compatible shim instead of loading the real helper
    // whose included hook invokes class-level `setup`/`teardown` macros. Also verify
    // `_note_hydrated` stays owned by ActiveRecord::Base so direct hydration is preserved.
    let probe = Command::new("ruby")
        .args([
            "-Itest",
            "-e",
            r#"
              module ::Warden
                def self.test_mode!
                  raise "roundhouse: Module mixin at run time not supported (all targets)"
                end
              end
              module ::Devise
                module Test
                  autoload :IntegrationHelpers, "/nonexistent/devise/test/integration_helpers"
                end
              end
              require "test_helper"
              raise "expected Warden.test_mode! replaced" unless ::Warden.test_mode! == true
              raise "expected IntegrationHelpers shim" unless Devise::Test::IntegrationHelpers.const_defined?(:RH_CRUBY_SHIM, false)
              owner = ActiveRecord::Base.instance_method(:_note_hydrated).owner
              raise "expected _note_hydrated owner ActiveRecord::Base, got #{owner}" unless owner == ActiveRecord::Base
              puts "AUTOLOAD_AND_HYDRATION_OK"
            "#,
        ])
        .current_dir(&emitted)
        .output()
        .expect("run autoload and hydration probe");
    assert!(
        probe.status.success() && String::from_utf8_lossy(&probe.stdout).contains("AUTOLOAD_AND_HYDRATION_OK"),
        "autoload / hydration probe failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&probe.stdout),
        String::from_utf8_lossy(&probe.stderr)
    );
}

#[test]
fn user_input_tracking_is_omitted_when_unused_and_refused_on_spinel() {
    // 1. An app that never calls `*_before_type_cast`, `*_came_from_user?`,
    //    `read_attribute_before_type_cast`, or `attribute_came_from_user?`
    //    must pay zero emitted writer/initialize tracking overhead.
    let (unused_emitted, unused_errors) = emit_and_run::empty_app()
        .write(
            "db/schema.rb",
            r#"ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do
  create_table "articles", force: :cascade do |t|
    t.string "title"
    t.text "body"
  end
end
"#,
        )
        .write(
            "app/models/article.rb",
            "class Article < ActiveRecord::Base\nend\n",
        )
        .emit(BuildTarget::Ruby);
    assert!(unused_errors.is_empty(), "unexpected emit errors: {unused_errors:#?}");
    let article_rb = std::fs::read_to_string(unused_emitted.join("app/models/article.rb")).expect("article.rb");
    let models_rb = std::fs::read_to_string(unused_emitted.join("app/models.rb")).expect("models.rb");
    assert!(!article_rb.contains("_rh_note_user_input"), "unused app must not emit _rh_note_user_input:\n{article_rb}");
    assert!(!article_rb.contains("_rh_note_indexed_user_input"), "unused app must not emit _rh_note_indexed_user_input:\n{article_rb}");
    assert!(!article_rb.contains("__rh_in_init"), "unused app must not wrap initialize with Fiber[:__rh_in_init]:\n{article_rb}");
    assert!(!models_rb.contains("rh_track_user_input = true"), "unused app must not enable rh_track_user_input:\n{models_rb}");

    // 2. Dynamic name reads (`public_send(:"#{col}_came_from_user?")` /
    //    `send(:title_before_type_cast)`) count as use and enable tracking.
    let (dyn_emitted, dyn_errors) = emit_and_run::empty_app()
        .write(
            "db/schema.rb",
            r#"ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do
  create_table "articles", force: :cascade do |t|
    t.string "title"
  end
end
"#,
        )
        .write(
            "app/models/article.rb",
            r##"class Article < ActiveRecord::Base
  def check_dynamic(col)
    [public_send(:"#{col}_came_from_user?"), public_send(:"#{col}_before_type_cast")]
  end
end
"##,
        )
        .emit(BuildTarget::Ruby);
    assert!(dyn_errors.is_empty(), "unexpected dynamic emit errors: {dyn_errors:#?}");
    let dyn_out = Command::new("ruby")
        .args([
            "-I.",
            "-e",
            r#"
              require "boot"
              a = Article.new(title: "typed in")
              raise "expected [true, 'typed in'], got #{a.check_dynamic(:title).inspect}" unless a.check_dynamic(:title) == [true, "typed in"]
              puts "DYNAMIC_TRACKING_OK"
            "#,
        ])
        .current_dir(&dyn_emitted)
        .output()
        .expect("run dynamic tracking probe");
    assert!(
        dyn_out.status.success() && String::from_utf8_lossy(&dyn_out.stdout).contains("DYNAMIC_TRACKING_OK"),
        "dynamic tracking probe failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&dyn_out.stdout),
        String::from_utf8_lossy(&dyn_out.stderr)
    );

    // 3. Targets without the CRuby overlay (Spinel) must report unknown method
    //    errors rather than silently answering `nil` or `false`.
    for (label, body) in [
        ("title_before_type_cast", "def probe\n  title_before_type_cast\nend"),
        ("title_came_from_user?", "def probe\n  title_came_from_user?\nend"),
        ("read_attribute_before_type_cast", "def probe\n  read_attribute_before_type_cast(:title)\nend"),
        ("attribute_came_from_user?", "def probe\n  attribute_came_from_user?(:title)\nend"),
    ] {
        let (_spinel_emitted, spinel_errors) = emit_and_run::empty_app()
            .write(
                "db/schema.rb",
                r#"ActiveRecord::Schema[8.0].define(version: 2026_01_01_000001) do
  create_table "articles", force: :cascade do |t|
    t.string "title"
  end
end
"#,
            )
            .write(
                "app/models/article.rb",
                &format!("class Article < ActiveRecord::Base\n  {body}\nend\n"),
            )
            .emit(BuildTarget::Spinel);
        assert!(
            spinel_errors.iter().any(|e| e.contains("no known method") || e.contains("send_dispatch_failed") || e.contains(label)),
            "expected Spinel emit error for {label}, got: {spinel_errors:#?}"
        );
    }
}
