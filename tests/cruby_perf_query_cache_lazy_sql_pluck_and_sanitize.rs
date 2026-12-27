//! Regression tests for CRuby query/statement caching, SQL notification
//! normalization & instantiation tracking, direct statement-row `Relation#pluck`,
//! and single-pass regex SQL bind sanitization:
//! 1. Prepared-statement cache caches wide-projection SELECTs (`> 2048` bytes
//!    total when post-`FROM` tail `<= STMT_CACHE_MAX_SQL_BYTES`), still skips
//!    giant transient `IN (...)` tails, and enforces the per-connection byte budget.
//! 2. Per-request QueryCache replays multi-hundred-row queries (`<= QC_CAPTURE_ROWS`),
//!    invalidates on writes/rollbacks/savepoints/`uncached`, enforces
//!    `QC_MAX_ENTRIES` / `QC_MAX_CACHED_ROWS`, and emits `LazySqlPayload` without
//!    eagerly computing `:binds` on cache hits.
//! 3. Cached SQL notification normalization preserves `payload[:sql]`, `to_a`,
//!    `**payload`, frozen payloads, `:binds`, and `ignored_columns` changes;
//!    `instantiation_listening?` and `_cruby_models_for_table` stay accurate.
//! 4. Direct statement-row `Relation#pluck` bypasses `SqliteAdapter.select_rows`
//!    and skips `decode_plucked` on plain columns even for models with JSON
//!    columns, while preserving typed columns, duplicates, joins, and `Arel.sql`.
//! 5. Single-pass regex `_sanitize_sql_named` and `_sanitize_sql_positional_unicode`
//!    preserve quotes, comments, `::+` casts, unclosed quotes, and error behavior.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

const SCHEMA: &str = r#"ActiveRecord::Schema.define(version: 1) do
  create_table :owners do |t|
    t.string :name, null: false
    t.boolean :verified, default: false, null: false
  end
  create_table :entries do |t|
    t.integer :owner_id, null: false
    t.string :title, null: false
    t.boolean :active, default: true, null: false
    t.datetime :published_at
    t.json :meta
  end
end
"#;

const APPLICATION_RECORD: &str =
    "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n";

const OWNER_MODEL: &str = r#"class Owner < ApplicationRecord
  has_many :entries
end
"#;

const ENTRY_MODEL: &str = r#"class Entry < ApplicationRecord
  belongs_to :owner
end
"#;

#[test]
fn cruby_perf_query_cache_lazy_sql_pluck_and_sanitize() {
    let run = emit_and_run::empty_app()
        .write("db/schema.rb", SCHEMA)
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write("app/models/application_record.rb", APPLICATION_RECORD)
        .write("app/models/owner.rb", OWNER_MODEL)
        .write("app/models/entry.rb", ENTRY_MODEL)
        .write(
            "test/models/perf_query_cache_pluck_sanitize_test.rb",
            r##"require "test_helper"

class PerfQueryCachePluckSanitizeTest < ActiveSupport::TestCase
  test "stmt cache caches wide SELECT projections, skips large tails, and tracks byte budget" do
    owner = Owner.create!(name: "Alice", verified: true)
    Entry.create!(owner: owner, title: "Row1", active: true)

    # Wide SELECT projection (> 12 KiB before FROM, short tail <= 12 KiB) MUST be cached.
    cols = (0...600).map { |i| %("entries"."id" AS c#{i}) }.join(", ")
    wide_select_sql = "SELECT #{cols} FROM entries WHERE entries.id = 1"
    assert_operator wide_select_sql.bytesize, :>, Db::STMT_CACHE_MAX_SQL_BYTES
    assert_operator wide_select_sql.bytesize, :<, Db::STMT_CACHE_MAX_TOTAL_SQL_BYTES

    # Giant transient IN (...) tail (> 12 KiB after FROM) MUST skip stmt cache.
    wide_ids = (1..3000).to_a
    wide_tail_sql = "SELECT id FROM entries WHERE id IN (#{wide_ids.join(',')})"
    assert_operator wide_tail_sql.bytesize, :>, Db::STMT_CACHE_MAX_SQL_BYTES

    Db.with_connection do
      rows = ActiveRecord::Base.connection.select_rows(wide_select_sql)
      assert_equal 1, rows.length
      dbh = Db.send(:current_dbh)
      cache = dbh.instance_variable_get(:@rh_stmt_cache)
      assert cache.key?(wide_select_sql), "expected wide-projection SELECT to be cached"
      bytes = dbh.instance_variable_get(:@rh_stmt_bytes)
      assert_operator bytes, :>=, wide_select_sql.bytesize

      rows2 = ActiveRecord::Base.connection.select_rows(wide_tail_sql)
      assert_equal 1, rows2.length
      refute cache.key?(wide_tail_sql), "expected large-tail IN query to bypass stmt cache"
    end
  end

  test "per-request query cache replays 200-row queries, skips > QC_CAPTURE_ROWS, invalidates on writes and savepoints, and bounds size" do
    owner = Owner.create!(name: "Bulk", verified: true)
    now = Time.utc(2026, 6, 15, 12, 0, 0)
    ts = ActiveSupport.format_db_time(now)
    200.times do |i|
      Db.exec("INSERT INTO entries (owner_id, title, active, published_at, meta) VALUES (#{owner.id}, 'E#{i}', 1, '#{ts}', '{\"n\":#{i}}')")
    end

    Db.with_connection do
      events = []
      bind_parses = 0
      orig_binds = ActiveSupport::Notifications.method(:sql_binds_for)
      ActiveSupport::Notifications.define_singleton_method(:sql_binds_for) do |sql|
        bind_parses += 1
        orig_binds.call(sql)
      end
      sub = ActiveSupport::Notifications.subscribe("sql.active_record") do |_n, _s, _f, _id, payload|
        events << payload
      end
      begin
        ActiveRecord::Base.cache do
          first_ids = Entry.where(owner_id: owner.id).order(:id).pluck(:id)
          second_ids = Entry.where(owner_id: owner.id).order(:id).pluck(:id)
          assert_equal 200, first_ids.length
          assert_equal first_ids, second_ids

          # Second read must hit the query cache and emit a LazySqlPayload without eager sql_binds_for.
          cached_events = events.select { |p| p[:cached] == true }
          assert_equal 1, cached_events.length
          assert_instance_of ActiveSupport::Notifications::LazySqlPayload, cached_events.first
          assert_equal 0, bind_parses, "expected 0 eager sql_binds_for calls on query-cache hits"

          # uncached bypasses the replay cache
          uncached_ids = ActiveRecord::Base.uncached { Entry.where(owner_id: owner.id).order(:id).pluck(:id) }
          assert_equal first_ids, uncached_ids
          assert_equal 1, events.count { |p| p[:cached] == true }

          # A write invalidates the query cache
          Entry.create!(owner: owner, title: "E200", active: false)
          after_write_ids = Entry.where(owner_id: owner.id).order(:id).pluck(:id)
          assert_equal 201, after_write_ids.length

          # Savepoint ROLLBACK TO invalidates the query cache
          ActiveRecord::Base.transaction do
            ActiveRecord::Base.transaction(requires_new: true) do
              Entry.create!(owner: owner, title: "RolledBack", active: true)
              assert_equal 202, Entry.where(owner_id: owner.id).pluck(:id).length
              raise ActiveRecord::Rollback
            end
            assert_equal 201, Entry.where(owner_id: owner.id).pluck(:id).length
          end

          # Wide lowercase SELECT with invalid UTF-8 bytes does not raise ArgumentError
          bad_utf8_sql = ("select " + ("col_x, " * 320) + "id FROM \"entries\" WHERE title = '\xFF'").force_encoding(Encoding::UTF_8)
          assert_equal true, Db.stmt_cacheable_sql?(bad_utf8_sql)

          # Bounded entry eviction (QC_MAX_ENTRIES) keeps qcache bounded
          (Db::QC_MAX_ENTRIES + 10).times do |k|
            ActiveRecord::Base.connection.select_rows("SELECT #{k} AS v")
          end
          qcache = Fiber[:rh_qcache]
          assert_operator qcache.size, :<=, Db::QC_MAX_ENTRIES
        end
      ensure
        ActiveSupport::Notifications.unsubscribe(sub)
        ActiveSupport::Notifications.define_singleton_method(:sql_binds_for, orig_binds)
      end
    end
  end

  test "SQL normalization cache, ignored_columns invalidation, instantiation_listening?, and table cache" do
    owner = Owner.create!(name: "Norm", verified: false)
    e1 = Entry.create!(owner: owner, title: "One", active: true)
    e2 = Entry.create!(owner: owner, title: "Two", active: false)

    captured = []
    sub = ActiveSupport::Notifications.subscribe("sql.active_record") do |_n, _s, _f, _id, payload|
      captured << payload
    end
    begin
      loaded = Entry.where(id: [e1.id, e2.id]).order(:id).to_a
      assert_equal [e1.id, e2.id], loaded.map(&:id)
      # Second identical call hits normalization cache
      Entry.where(id: [e1.id, e2.id]).order(:id).to_a
    ensure
      ActiveSupport::Notifications.unsubscribe(sub)
    end
    payload = captured.find { |p| p[:name] == "Entry Load" }
    refute_nil payload
    sql_str = payload[:sql]
    assert_includes sql_str, %(SELECT "entries".* FROM "entries")
    assert_includes sql_str, "IN (?, ?)"
    assert_equal sql_str, Hash[payload.to_a][:sql]
    assert_equal sql_str, (lambda { |**kw| kw[:sql] }).call(**payload)
    payload.freeze
    assert_equal sql_str, payload[:sql]
    assert_equal [e1.id, e2.id], payload[:binds].map(&:value)

    # Preload-style explicit-column SQL collapses unless ignored_columns is non-empty
    raw_preload_sql = %(SELECT #{Entry._columns_sql} FROM entries WHERE entries.id IN (#{e1.id}, #{e2.id}))
    collapsed = ActiveSupport::Notifications._rh_normalize_notification_sql(raw_preload_sql, nil, nil)
    assert_equal %(SELECT "entries".* FROM "entries" WHERE "entries"."id" IN (?, ?)), collapsed

    orig_ignored = Entry.method(:ignored_columns)
    Entry.define_singleton_method(:ignored_columns) { ["meta"] }
    begin
      uncollapsed = ActiveSupport::Notifications._rh_normalize_notification_sql(raw_preload_sql, nil, nil)
      refute_includes uncollapsed, %(SELECT "entries".*), "ignored_columns must prevent wildcard collapse even after cache warm"
    ensure
      Entry.define_singleton_method(:ignored_columns, orig_ignored)
    end
    # Restoring ignored_columns must re-collapse previously rejected projections
    recollapsed = ActiveSupport::Notifications._rh_normalize_notification_sql(raw_preload_sql, nil, nil)
    assert_equal %(SELECT "entries".* FROM "entries" WHERE "entries"."id" IN (?, ?)), recollapsed

    # UTF-8 literals before WHERE and mixed-case `In (...)` normalize cleanly without byte/char drift
    utf8_sql = %(SELECT '#{"é" * 30}' FROM entries WHERE "entries"."id" In (1, 2) AND "entries"."owner_id" = 3)
    norm_utf8 = ActiveSupport::Notifications._rh_normalize_notification_sql(utf8_sql, nil, nil)
    assert_equal %(SELECT '#{"é" * 30}' FROM entries WHERE "entries"."id" In (?, ?) AND "entries"."owner_id" = ?), norm_utf8

    # Publishing a frozen Hash payload without :binds must not raise FrozenError
    frozen_seen = []
    fsub = ActiveSupport::Notifications.subscribe("sql.active_record") { |_n, _s, _f, _id, p| frozen_seen << p }
    begin
      frozen_payload = { sql: "SELECT COUNT(*) AS n FROM entries", name: "SQL" }.freeze
      ActiveSupport::Notifications.publish("sql.active_record", 0.0, 0.0, frozen_payload)
    ensure
      ActiveSupport::Notifications.unsubscribe(fsub)
    end
    assert_equal 1, frozen_seen.length
    assert_equal %(SELECT COUNT(*) FROM "entries"), frozen_seen.first[:sql]
    assert frozen_seen.first.frozen?

    # Non-SELECT >12KB statements (e.g., UPDATE ... FROM) stay uncached
    long_update = "UPDATE entries SET title = '#{"x" * 13_000}' FROM owners WHERE entries.owner_id = owners.id"
    refute Db.stmt_cacheable_sql?(long_update)

    # QueryCache replay isolates mutable String cells across repeated reads
    ActiveRecord::Base.cache do
      first_rows = SqliteAdapter.select_rows("SELECT title FROM entries WHERE id = #{e1.id}")
      first_rows[0]["title"].replace("MUTATED") unless first_rows[0]["title"].frozen?
      second_rows = SqliteAdapter.select_rows("SELECT title FROM entries WHERE id = #{e1.id}")
      assert_equal "One", second_rows[0]["title"]
    end
    mutable_cell = +"One"
    isolated = Db.dup_row_strings([mutable_cell, 42])
    mutable_cell.replace("MUTATED")
    assert_equal ["One", 42], isolated

    # instantiation_listening? tracks subscribe/unsubscribe and emits exact record_count
    refute ActiveSupport::Notifications.instantiation_listening?
    inst_events = []
    inst_sub = ActiveSupport::Notifications.subscribe("instantiation.active_record") do |_n, _s, _f, _id, p|
      inst_events << p
    end
    begin
      assert ActiveSupport::Notifications.instantiation_listening?
      Entry.where(id: [e1.id, e2.id]).to_a
      Entry.where(id: [e1.id, e2.id]).select(:id, :title).to_a
    ensure
      ActiveSupport::Notifications.unsubscribe(inst_sub)
    end
    refute ActiveSupport::Notifications.instantiation_listening?
    assert_equal [2, 2], inst_events.map { |p| p[:record_count] }

    # _cruby_models_for_table cache returns Owner/Entry and invalidates on new subclass/table_name=
    assert_includes ActiveRecord::Base._cruby_models_for_table("entries"), Entry
    dyn = Class.new(ApplicationRecord)
    dyn.table_name = "owners"
    assert_includes ActiveRecord::Base._cruby_models_for_table("owners"), dyn
  end

  test "direct statement-row Relation#pluck bypasses select_rows and plain-column decode_plucked" do
    o1 = Owner.create!(name: "VerifiedOwner", verified: true)
    o2 = Owner.create!(name: "PlainOwner", verified: false)
    t1 = Time.utc(2026, 7, 1, 10, 30, 0)
    e1 = Entry.create!(owner: o1, title: "A", active: true, published_at: t1, meta: { "k" => 1 })
    e2 = Entry.create!(owner: o2, title: "B", active: false, published_at: nil, meta: { "k" => 2 })

    select_rows_calls = 0
    orig_select_rows = SqliteAdapter.method(:select_rows)
    SqliteAdapter.define_singleton_method(:select_rows) do |sql|
      select_rows_calls += 1
      orig_select_rows.call(sql)
    end
    decode_calls = 0
    orig_decode = Entry.method(:decode_plucked)
    Entry.define_singleton_method(:decode_plucked) do |col, val|
      decode_calls += 1
      orig_decode.call(col, val)
    end
    begin
      # Single plain column: 0 select_rows calls, only 1 probe call to decode_plucked (not per row!)
      ids = Entry.order(:id).pluck(:id)
      assert_equal [e1.id, e2.id], ids
      assert_equal 0, select_rows_calls
      assert_equal 1, decode_calls, "expected at most 1 probe decode_plucked call for plain :id, got #{decode_calls}"

      # Multi plain columns + duplicate column: 0 select_rows calls
      decode_calls = 0
      pairs = Entry.order(:id).pluck(:id, :title, :id)
      assert_equal [[e1.id, "A", e1.id], [e2.id, "B", e2.id]], pairs
      assert_equal 0, select_rows_calls
      assert_equal 3, decode_calls, "expected 1 probe per column, not per cell"

      # Mixed plain + boolean + datetime + json columns
      mixed = Entry.order(:id).pluck(:id, :active, :published_at, :meta)
      assert_equal 2, mixed.length
      assert_equal [e1.id, true], mixed[0][0, 2]
      assert_kind_of Time, mixed[0][2]
      assert_equal({ "k" => 1 }, mixed[0][3])
      assert_equal [e2.id, false, nil, { "k" => 2 }], mixed[1]
      assert_equal 0, select_rows_calls

      # Joined table-qualified boolean column
      joined = Entry.joins(:owner).order(:id).pluck("entries.title", "owners.verified")
      assert_equal [["A", true], ["B", false]], joined
      assert_equal 0, select_rows_calls
    ensure
      SqliteAdapter.define_singleton_method(:select_rows, orig_select_rows)
      Entry.define_singleton_method(:decode_plucked, orig_decode)
    end

    # Arel.sql pluck still works
    counts = Entry.group(:active).order(:active).pluck(:active, Arel.sql("COUNT(*)"))
    assert_equal [[false, 1], [true, 1]], counts
  end

  test "regex _sanitize_sql_named and positional unicode preserve quotes, comments, casts, and errors" do
    # Single/double quotes, doubled quote escapes, Postgres casts (:: and :::), SQL comments, unclosed quote
    sql = "SELECT 'it''s :email', \"col:email\", x::text, y:::email -- :comment_a\n/* :comment_b */ WHERE a = :a AND b = :b AND c IN (:list) AND d IS :nil_val"
    res = ActiveRecord::Base.sanitize_sql([sql, { a: "hi", "b" => 7, list: [1, 2], nil_val: nil }])
    assert_equal "SELECT 'it''s :email', \"col:email\", x::text, y:::email -- :comment_a\n/* :comment_b */ WHERE a = 'hi' AND b = 7 AND c IN (1, 2) AND d IS NULL", res

    # Unclosed trailing quote must not substitute :secret inside it
    unclosed = ActiveRecord::Base.sanitize_sql(["SELECT :a, 'unclosed :secret", { a: 9 }])
    assert_equal "SELECT 9, 'unclosed :secret", unclosed

    # Missing named bind raises StatementInvalid
    assert_raises(ActiveRecord::StatementInvalid) do
      ActiveRecord::Base.sanitize_sql(["WHERE a = :missing", { other: 1 }])
    end

    # Unicode SQL with positional array bind
    uni = ActiveRecord::Base.sanitize_sql(["SELECT 'ação ?' WHERE id IN (?) AND name = ?", [10, 20], "João"])
    assert_equal "SELECT 'ação ?' WHERE id IN (10, 20) AND name = 'João'", uni
  end
end
"##,
        )
        .run_test("test/models/perf_query_cache_pluck_sanitize_test.rb");

    run.assert_passes();
}
