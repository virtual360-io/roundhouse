//! End-to-end CRuby tests for Wave 2 fixes:
//! - PostgreSQL single-statement batched `TRUNCATE TABLE ... RESTART IDENTITY CASCADE`,
//!   transactional fixture reuse (`__fixtures_dirty` + `FixtureLoader.clear_caches!`),
//!   single-transaction schema loading (`BEGIN`/`COMMIT`), bulk `schema_migrations` inserts,
//!   and `ActiveRecord::Base.while_preventing_writes` / `connected_to` on PostgreSQL
//! - `attr_accessor` / `attr_reader` / `attr_writer` inside `ActiveSupport::Concern`
//!   `class_methods do ... end` spliced onto includers
//! - `config.active_record.encryption.*` lifted from `config/environments/*.rb` gated by `Rails.env`
//! - Top-level `ActiveSupport::TestCase.include(Mod)` in `test/support/*.rb` and
//!   `shared_only_on_ref` preservation when another support helper includes a shared module
//! - `ActionCable::Connection::Base#env` and `ActionView::TestCase::TestController` delegation

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/pg_test_url.rs"]
mod pg_test_url;

use roundhouse::project::BuildTarget;
use std::process::Command;

const SQLITE_SCHEMA: &str = r#"
ActiveRecord::Schema[8.1].define(version: 2026_01_01_000001) do
  create_table "widgets", force: :cascade do |t|
    t.string "name", null: false
    t.string "secret"
    t.datetime "created_at", null: false
    t.datetime "updated_at", null: false
  end
end
"#;

const PG_STRUCTURE: &str = r#"CREATE TABLE widgets (
    id bigserial NOT NULL,
    name character varying NOT NULL,
    created_at timestamp without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT widgets_pkey PRIMARY KEY (id)
);

CREATE TABLE notes (
    id bigserial NOT NULL,
    body character varying NOT NULL,
    created_at timestamp without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT notes_pkey PRIMARY KEY (id)
);
"#;

const PG_DATABASE_YML: &str = r#"default: &default
  adapter: postgresql
  encoding: unicode

development:
  <<: *default
  database: wave2_dev

test:
  <<: *default
  database: wave2_test
"#;

const TEST_ENV_RB: &str = r#"
Rails.application.configure do
  config.active_record.encryption.primary_key = "p" * 32
  config.active_record.encryption.deterministic_key = "d" * 32
  config.active_record.encryption.key_derivation_salt = "s" * 32
end
"#;

const WIDGET_RB: &str = r#"
class Widget < ApplicationRecord
  encrypts :secret
end
"#;

const CACHE_FLAG_CONCERN_RB: &str = r#"
module CacheFlagConcern
  extend ActiveSupport::Concern

  class_methods do
    attr_accessor :cache_enabled
  end
end
"#;

const FLAGGED_BOX_RB: &str = r#"
class FlaggedBox
  include CacheFlagConcern
end
"#;

const CABLE_CONNECTION_RB: &str = r#"
module ApplicationCable
  class Connection < ActionCable::Connection::Base
    identified_by :env_actor

    def connect
      self.env_actor = env["HTTP_X_ENV_ACTOR"]
    end
  end
end
"#;

const GREETING_HELPER_RB: &str = r#"
module GreetingHelper
  def greeting_with_controller_flag
    "flag=#{controller.wizard_step}|path=#{controller.controller_path}|req=#{!controller.request.nil?}"
  end
end
"#;

const SUPPORT_MRO_B_RB: &str = r#"
module MroHelperB
  def mro_winner
    "from-B"
  end
end
"#;

const SUPPORT_MRO_C_RB: &str = r#"
module MroHelperC
  def mro_winner
    "from-C"
  end
end
"#;

const SUPPORT_INTEGRATION_ONLY_RB: &str = r#"
module IntegrationOnlyHelper
  def scoped_helper_origin
    "from-integration"
  end
end

ActionDispatch::IntegrationTest.include(IntegrationOnlyHelper)
"#;

const SUPPORT_SHARED_RB: &str = r#"
module SharedFixtureHelper
  def shared_magic_value
    "from-shared-helper"
  end

  def scoped_helper_origin
    "from-common"
  end
end
"#;

const SUPPORT_CASE_RB: &str = r#"
module CaseSupportHelper
  include SharedFixtureHelper
  include MroHelperB
  include MroHelperC

  def composed_helper_value
    "composed:#{shared_magic_value}"
  end
end

ActiveSupport::TestCase.include(CaseSupportHelper)
"#;

const SUPPORT_EXTRA_RB: &str = r#"
module ExtraWrapperHelper
  include CaseSupportHelper

  def wrapped_helper_value
    "wrapped:#{composed_helper_value}"
  end
end
"#;

const SQLITE_TEST_RB: &str = r#"
require "test_helper"

class CrubyWave2SqliteTest < ActiveSupport::TestCase
  include ExtraWrapperHelper

  test "env encryption keys lifted from config/environments/test.rb" do
    w = Widget.create!(name: "alpha", secret: "top-secret")
    assert_equal "top-secret", Widget.find(w.id).secret
    raw = ActiveRecord::Base.connection.select_value("SELECT secret FROM widgets WHERE id = #{w.id}")
    refute_equal "top-secret", raw
  end

  test "concern class_methods attr_accessor is spliced onto includer" do
    FlaggedBox.cache_enabled = true
    assert_equal true, FlaggedBox.cache_enabled
  end

  test "test support direct include and transitive shared module" do
    assert_equal "from-shared-helper", shared_magic_value
    assert_equal "composed:from-shared-helper", composed_helper_value
    assert_equal "wrapped:composed:from-shared-helper", wrapped_helper_value
    assert_equal "from-C", mro_winner
    assert_equal "from-common", scoped_helper_origin
  end
end
"#;

const CABLE_TEST_RB: &str = r#"
require "test_helper"

class ApplicationCableEnvAccessorTest < ActionCable::Connection::TestCase
  test "connection#env delegates to request.env" do
    connect "/cable", headers: { "X-Env-Actor" => "actor-99" }
    assert_equal "actor-99", connection.env_actor
  end
end
"#;

const HELPER_TEST_RB: &str = r#"
require "test_helper"

class GreetingHelperTest < ActionView::TestCase
  def wizard_step
    "step-2"
  end

  def controller_path
    "custom/greetings"
  end

  test "TestController preserves request and controller_path while delegating test methods" do
    assert_equal "flag=step-2|path=custom/greetings|req=true", greeting_with_controller_flag
  end
end
"#;

const PG_TEST_RB: &str = r#"
require "test_helper"

class CrubyWave2PgTest < ActiveSupport::TestCase
  test "first transactional test creates row" do
    assert_equal 1, Widget.count
    Widget.create!(name: "ephemeral-one")
    assert_equal 2, Widget.count
  end

  test "second transactional test sees rolled back state without re-truncating" do
    assert_equal 1, Widget.count
    assert_equal "seed-widget", Widget.first.name
    Widget.create!(name: "ephemeral-two")
    assert_equal 2, Widget.count
  end
end
"#;

#[test]
fn cruby_wave2_concern_attr_env_encryption_support_cable_and_helper() {
    let app = || {
        emit_and_run::empty_app()
            .write("db/schema.rb", SQLITE_SCHEMA)
            .write("config/environments/test.rb", TEST_ENV_RB)
            .write(
                "app/models/application_record.rb",
                "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
            )
            .write("app/models/widget.rb", WIDGET_RB)
            .write("app/models/concerns/cache_flag_concern.rb", CACHE_FLAG_CONCERN_RB)
            .write("app/models/flagged_box.rb", FLAGGED_BOX_RB)
            .write("app/channels/application_cable/connection.rb", CABLE_CONNECTION_RB)
            .write("app/helpers/greeting_helper.rb", GREETING_HELPER_RB)
            .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
            .write("test/support/a_integration_only_helper.rb", SUPPORT_INTEGRATION_ONLY_RB)
            .write("test/support/mro_helper_b.rb", SUPPORT_MRO_B_RB)
            .write("test/support/mro_helper_c.rb", SUPPORT_MRO_C_RB)
            .write("test/support/shared_fixture_helper.rb", SUPPORT_SHARED_RB)
            .write("test/support/case_support_helper.rb", SUPPORT_CASE_RB)
            .write("test/support/extra_wrapper_helper.rb", SUPPORT_EXTRA_RB)
            .write(
                "test/test_helper.rb",
                "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\nDir[Rails.root.join(\"test/support/**/*.rb\")].sort.each { |f| require f }\n",
            )
            .write("test/models/cruby_wave2_sqlite_test.rb", SQLITE_TEST_RB)
            .write("test/channels/application_cable_env_accessor_test.rb", CABLE_TEST_RB)
            .write("test/helpers/greeting_helper_test.rb", HELPER_TEST_RB)
    };

    let errors = app().check_errors();
    assert!(errors.is_empty(), "unexpected check errors: {errors:#?}");

    app()
        .run_tests(&[
            "test/models/cruby_wave2_sqlite_test.rb",
            "test/channels/application_cable_env_accessor_test.rb",
            "test/helpers/greeting_helper_test.rb",
        ])
        .assert_passes();
}

#[test]
fn cruby_postgresql_batched_truncate_and_transactional_fixture_reuse() {
    let app = emit_and_run::empty_app()
        .write("config/database.yml", PG_DATABASE_YML)
        .write("db/structure.sql", PG_STRUCTURE)
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/widget.rb", "class Widget < ApplicationRecord\nend\n")
        .write("app/models/note.rb", "class Note < ApplicationRecord\nend\n")
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write("test/fixtures/widgets.yml", "one:\n  name: seed-widget\n")
        .write(
            "test/test_helper.rb",
            "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\n",
        )
        .write("test/models/cruby_wave2_pg_test.rb", PG_TEST_RB);

    let (emitted, errors) = app.emit(BuildTarget::Ruby);
    assert!(errors.is_empty(), "unexpected emit errors: {errors:#?}");

    let helper = std::fs::read_to_string(emitted.join("test/test_helper.rb")).expect("test_helper");
    assert!(helper.contains("Db.exec(\"BEGIN\")"), "expected transactional schema load:\n{helper}");
    assert!(helper.contains("Db.exec(\"COMMIT\")"), "expected transactional schema load:\n{helper}");

    let test_file =
        std::fs::read_to_string(emitted.join("test/models/cruby_wave2_pg_test.rb")).expect("test");
    assert!(
        test_file.contains("TRUNCATE TABLE") && test_file.contains("RESTART IDENTITY CASCADE"),
        "expected single batched PG TRUNCATE:\n{test_file}"
    );
    assert!(
        !test_file.contains("_adapter_truncate"),
        "expected batched TRUNCATE instead of per-model _adapter_truncate:\n{test_file}"
    );
    assert!(
        test_file.contains("__fixtures_dirty") && test_file.contains("FixtureLoader.clear_caches!"),
        "expected transactional fixture reuse in autorun shim:\n{test_file}"
    );

    let Some(pg) = pg_test_url::pg_test_db("cruby_pg_wave2") else {
        return;
    };
    let out = Command::new("ruby")
        .arg("test/models/cruby_wave2_pg_test.rb")
        .current_dir(&emitted)
        .env("DATABASE_URL", &pg.url)
        .output()
        .expect("run emitted pg test");
    assert!(
        out.status.success(),
        "pg test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Also verify PG runtime fallbacks for while_preventing_writes / connected_to / current_role / current_shard,
    // Enumerator fiber inheritance, nested scope overrides, and actual ReadOnlyError enforcement on PG writes.
    let probe = Command::new("ruby")
        .args([
            "-Itest",
            "-e",
            r#"
              require "test_helper"
              raise "expected false" if ActiveRecord::Base.current_preventing_writes
              ActiveRecord::Base.while_preventing_writes do
                raise "expected true" unless ActiveRecord::Base.current_preventing_writes
                raise "while_preventing_writes must keep role :writing" unless ActiveRecord::Base.current_role == :writing
                raise "expected connected_to?(:writing)" unless ActiveRecord::Base.connected_to?(role: :writing)
                # Fiber/Enumerator inheritance
                fib_val = Enumerator.new { |y| y << ActiveRecord::Base.current_preventing_writes }.next
                raise "expected fiber inheritance true" unless fib_val == true
                # Reads still work
                Widget.count
                # Raw SQL write is blocked
                blocked_raw = false
                begin
                  Db.exec("UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_raw = true
                end
                raise "expected raw write blocked" unless blocked_raw
                # Prepared AR write is blocked
                blocked_ar = false
                begin
                  Widget.create!(name: "blocked")
                rescue ActiveRecord::ReadOnlyError
                  blocked_ar = true
                end
                raise "expected AR write blocked" unless blocked_ar
                # Nested PG block comments, dollar-quoted / E'...' literals, identifiers with $tag$,
                # data-modifying CTEs, and multi-statement SQL after SELECT / BEGIN
                ActiveRecord::Base.connection.select_value("/* outer /* nested */ UPDATE widgets */ SELECT 1")
                ActiveRecord::Base.connection.select_value("WITH x AS (SELECT $msg$Press ) UPDATE ( to continue$msg$ AS message) SELECT * FROM x")
                ActiveRecord::Base.connection.select_value("WITH x AS (SELECT E'foo\\' ) UPDATE (' AS msg) SELECT * FROM x")
                ActiveRecord::Base.connection.select_value("WITH x AS (SELECT replace('abc', 'a', 'z') AS v) SELECT * FROM x")
                blocked_nested = false
                begin
                  Db.exec("/* outer /* nested */ SELECT 1 */ UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_nested = true
                end
                raise "expected nested comment before write blocked" unless blocked_nested
                blocked_escape = false
                begin
                  Db.exec("WITH x AS (SELECT E'foo\\\\' ) UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_escape = true
                end
                raise "expected E-string closing quote before CTE write blocked" unless blocked_escape
                blocked_ident_dollar = false
                begin
                  Db.exec("WITH foo$tag$ AS (SELECT 1) UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_ident_dollar = true
                end
                raise "expected identifier with $tag$ before CTE write blocked" unless blocked_ident_dollar
                blocked_cte_write = false
                begin
                  Db.exec("WITH changed AS (DELETE FROM widgets RETURNING *) SELECT * FROM changed")
                rescue ActiveRecord::ReadOnlyError
                  blocked_cte_write = true
                end
                raise "expected data-modifying CTE blocked" unless blocked_cte_write
                blocked_multi_stmt = false
                begin
                  Db.exec("SELECT 1; UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_multi_stmt = true
                end
                raise "expected multi-statement write after SELECT blocked" unless blocked_multi_stmt
                blocked_quoted_cte = false
                begin
                  Db.exec("WITH \"x\" AS (SELECT 1) UPDATE widgets SET name = 'blocked'")
                rescue ActiveRecord::ReadOnlyError
                  blocked_quoted_cte = true
                end
                raise "expected quoted CTE name before write blocked" unless blocked_quoted_cte
              end
              raise "expected restored false" if ActiveRecord::Base.current_preventing_writes
              ActiveRecord::Base.connected_to(role: :reading) do
                raise "expected :reading" unless ActiveRecord::Base.current_role == :reading
                raise "expected preventing in :reading" unless ActiveRecord::Base.current_preventing_writes
                ActiveRecord::Base.connected_to(role: :writing) do
                  raise "expected :writing inside nested scope" unless ActiveRecord::Base.current_role == :writing
                  raise "expected writing allowed inside nested :writing" if ActiveRecord::Base.current_preventing_writes
                end
                raise "expected restored :reading" unless ActiveRecord::Base.current_role == :reading
                raise "expected restored preventing in :reading" unless ActiveRecord::Base.current_preventing_writes
              end
              raise "expected :writing" unless ActiveRecord::Base.current_role == :writing
              raise "expected :default" unless ActiveRecord::Base.current_shard == :default
              puts "PG_PREVENT_WRITES_OK"
            "#,
        ])
        .current_dir(&emitted)
        .env("DATABASE_URL", &pg.url)
        .output()
        .expect("run pg prevent_writes probe");
    assert!(
        probe.status.success() && String::from_utf8_lossy(&probe.stdout).contains("PG_PREVENT_WRITES_OK"),
        "pg prevent_writes probe failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&probe.stdout),
        String::from_utf8_lossy(&probe.stderr)
    );

    // Worker thread writing via Rails.application.executor.wrap (separate leased
    // connection outside the test transaction) must dirty fixtures so the next
    // transactional test starts from the seeded fixture state.
    let worker_app = emit_and_run::empty_app()
        .write("config/database.yml", PG_DATABASE_YML)
        .write("db/structure.sql", PG_STRUCTURE)
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/widget.rb", "class Widget < ApplicationRecord\nend\n")
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write("test/fixtures/widgets.yml", "one:\n  name: seed-widget\n")
        .write(
            "test/test_helper.rb",
            "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\n",
        )
        .write(
            "test/models/worker_write_txn_test.rb",
            r#"require "test_helper"

class WorkerWriteTxnTest < ActiveSupport::TestCase
  test "01 worker writes via executor lease outside test transaction" do
    assert_equal 1, Widget.count
    t = Thread.new do
      Rails.application.executor.wrap do
        Widget.create!(name: "from-worker")
      end
    end
    t.join
  end

  test "02 next transactional test sees clean seeded state after worker write" do
    assert_equal 1, Widget.count
    assert_equal "seed-widget", Widget.first.name
  end
end
"#,
        );
    let (worker_emitted, worker_errors) = worker_app.emit(BuildTarget::Ruby);
    assert!(worker_errors.is_empty(), "unexpected worker emit errors: {worker_errors:#?}");
    let worker_out = Command::new("ruby")
        .arg("test/models/worker_write_txn_test.rb")
        .current_dir(&worker_emitted)
        .env("DATABASE_URL", &pg.url)
        .output()
        .expect("run worker txn test");
    assert!(
        worker_out.status.success(),
        "worker txn isolation failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&worker_out.stdout),
        String::from_utf8_lossy(&worker_out.stderr)
    );
}

#[test]
fn cruby_wave2_include_precedence_env_guard_and_fallback_runner_hooks() {
    let app = emit_and_run::empty_app()
        .write("db/schema.rb", SQLITE_SCHEMA)
        .write(
            "config/environments/test.rb",
            r#"Rails.application.configure do
  next unless ENV["ENABLE_TEST_ENCRYPTION"] == "1"
  config.active_record.encryption.primary_key = ENV.fetch("UNSET_REQUIRED_ENC_KEY")
end
"#,
        )
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/widget.rb", "class Widget < ApplicationRecord\nend\n")
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write(
            "test/support/include_precedence_helpers.rb",
            r#"module DirectFirstHelper
  def direct_order_val
    "first"
  end
end

module DirectLastHelper
  def direct_order_val
    "last"
  end
end

module MultiArgFirstHelper
  def multi_arg_val
    "arg-first"
  end
end

module MultiArgSecondHelper
  def multi_arg_val
    "arg-second"
  end
end

module IntegrationArgFirstHelper
  class ScopedToken
    def self.label
      "scoped-token-ok"
    end
  end

  def integration_arg_val
    "int-first:#{ScopedToken.label}"
  end
end

module IntegrationArgSecondHelper
  def integration_arg_val
    "int-second"
  end
end

module TransitiveInnerHelper
  def transitive_reinclude_val
    "from-inner"
  end
end

module TransitiveOuterHelper
  include TransitiveInnerHelper
end

module TransitiveMidHelper
  def transitive_reinclude_val
    "from-mid"
  end
end

ActiveSupport::TestCase.include(DirectFirstHelper)
ActiveSupport::TestCase.include(DirectLastHelper)
ActiveSupport::TestCase.include(DirectFirstHelper)
ActiveSupport::TestCase.include(MultiArgFirstHelper, MultiArgSecondHelper)
ActionDispatch::IntegrationTest.include(IntegrationArgFirstHelper, IntegrationArgSecondHelper)
ActionDispatch::IntegrationTest.include(TransitiveOuterHelper)
ActionDispatch::IntegrationTest.include(TransitiveMidHelper)
ActionDispatch::IntegrationTest.include(TransitiveInnerHelper)
"#,
        )
        .write(
            "test/test_helper.rb",
            "require_relative \"../config/environment\"\nrequire \"rails/test_help\"\nDir[Rails.root.join(\"test/support/**/*.rb\")].sort.each { |f| require f }\n",
        )
        .write(
            "test/controllers/include_precedence_controller_test.rb",
            r#"require "test_helper"

class IncludePrecedenceControllerTest < ActionDispatch::IntegrationTest
  test "direct includes follow Ruby MRO for multi-statement, re-include, transitive re-include, nested class, and multi-arg calls" do
    assert_equal "last", direct_order_val
    assert_equal "arg-first", multi_arg_val
    assert_equal "int-first:scoped-token-ok", integration_arg_val
    assert_equal "from-mid", transitive_reinclude_val
  end
end
"#,
        );

    let (emitted, errors) = app.emit(BuildTarget::Ruby);
    assert!(errors.is_empty(), "unexpected emit errors: {errors:#?}");

    // Runs without setting ENABLE_TEST_ENCRYPTION / UNSET_REQUIRED_ENC_KEY:
    // proves the `next unless` guard prevented lifting the guarded ENV.fetch.
    let out = Command::new("ruby")
        .arg("test/controllers/include_precedence_controller_test.rb")
        .current_dir(&emitted)
        .output()
        .expect("run include precedence test");
    assert!(
        out.status.success(),
        "include precedence / env guard test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Fallback runner: `run` hook raising TestSkipped before `super` must skip
    // without aborting subsequent classes, and `run` omitting `super` must fail
    // with "test body did not run".
    let skip_probe = Command::new("ruby")
        .args([
            "-Itest",
            "-e",
            r#"
              require "test_helper"
              class SkipInRunHookTest < ActiveSupport::TestCase
                def run
                  skip "not configured"
                  super
                end
                def test_a
                  raise "should not execute"
                end
              end
              class AfterSkipHookTest < ActiveSupport::TestCase
                def test_still_runs
                  raise "mismatch" unless 1 + 1 == 2
                end
              end
            "#,
        ])
        .current_dir(&emitted)
        .output()
        .expect("run fallback skip hook probe");
    let skip_stdout = String::from_utf8_lossy(&skip_probe.stdout);
    assert!(
        skip_probe.status.success()
            && skip_stdout.contains("SKIP SkipInRunHookTest#test_a: not configured")
            && skip_stdout.contains("AfterSkipHookTest: 1 tests passed"),
        "fallback skip-in-run hook failed:\nstdout:\n{}\nstderr:\n{}",
        skip_stdout,
        String::from_utf8_lossy(&skip_probe.stderr)
    );

    let unrun_probe = Command::new("ruby")
        .args([
            "-Itest",
            "-e",
            r#"
              require "test_helper"
              class OmittedSuperRunHookTest < ActiveSupport::TestCase
                def run
                  # intentionally omits super
                end
                def test_never_called
                  assert true
                end
              end
            "#,
        ])
        .current_dir(&emitted)
        .output()
        .expect("run fallback omitted super probe");
    let unrun_stdout = String::from_utf8_lossy(&unrun_probe.stdout);
    assert!(
        !unrun_probe.status.success()
            && unrun_stdout.contains("FAIL OmittedSuperRunHookTest#test_never_called: test body did not run"),
        "fallback omitted-super detection failed:\nstdout:\n{}\nstderr:\n{}",
        unrun_stdout,
        String::from_utf8_lossy(&unrun_probe.stderr)
    );
}
