//! Regressions for:
//! 1. Concern `class_methods` overridden on an including model with `super(...)` and bare `super`.
//! 2. Private class methods (`private` inside `class << self`) with query roots stay private
//!    and are not qualified with an explicit `Model.` receiver by `scope_chain`.
//! 3. Union-typed receivers (`Group | UnassignedGroup`) do not fall back to name-based
//!    `has_many` lowering when a concrete non-model variant is present.
//! 4. Bare visibility toggles inside `class << self` do not mark a model in `open_singletons`,
//!    allowing cross-model `inclusion: { in: Model.enum_plural.keys }` folding; and
//!    `attribute :due_on, :date` casts dates on CRuby/JRuby.
//! 5. Stdlib `Logger.new(io)` works on CRuby/JRuby without hitting `BasicObject#initialize`.
//! 6. `ActiveSupport::EnvironmentInquirer` predicates and `local?` / `"local"` guard.
//! 7. `favicon_link_tag` helper in views.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

const SCHEMA: &str = r#"ActiveRecord::Schema[8.1].define(version: 1) do
  create_table "api_keys", force: :cascade do |t|
    t.string "name", null: false
    t.string "digest", null: false
    t.string "last4", null: false
  end
  create_table "groups", force: :cascade do |t|
    t.string "name", null: false
  end
  create_table "members", force: :cascade do |t|
    t.integer "group_id"
    t.string "name", null: false
    t.boolean "active", default: true, null: false
  end
  create_table "ratings", force: :cascade do |t|
    t.string "kind", null: false
    t.integer "score", null: false
  end
  create_table "jobs", force: :cascade do |t|
    t.string "role"
  end
  create_table "rooms", force: :cascade do |t|
    t.string "name", null: false
  end
  create_table "notes", force: :cascade do |t|
    t.integer "room_id", null: false
    t.string "body", null: false
  end
end
"#;

const TOKENABLE_RB: &str = r##"module Tokenable
  extend ActiveSupport::Concern

  PREFIX = "tok_"

  class_methods do
    def make_digest(raw)
      "#{PREFIX}#{raw}"
    end

    def issue!(**attributes)
      raw = "abcd1234"
      [ create!(**attributes, **token_attrs(raw)), raw ]
    end

    def token_attrs(raw)
      { digest: make_digest(raw) }
    end

    def transform_value(x = 1)
      block_given? ? yield(x) : :missing
    end
  end
end
"##;

const STEP_A_RB: &str = r#"module StepA
  extend ActiveSupport::Concern

  class_methods do
    def trace_chain
      [ "A" ]
    end

    def f
      :tail_f
    end

    def other_f
      :tail_other_f
    end
  end
end
"#;

const STEP_B_RB: &str = r#"module StepB
  extend ActiveSupport::Concern

  class_methods do
    def trace_chain
      [ "B" ] + super
    end

    def other_f
      [ :near_other_f, super ]
    end
  end
end
"#;

const BASE_DELEGATOR_RB: &str = r#"class BaseDelegator
  include StepA

  def self.f
    :parent_f
  end
end
"#;

const CHILD_DELEGATOR_RB: &str = r#"class ChildDelegator < BaseDelegator
  include StepA

  def self.f
    [ :child_f, super ]
  end
end

class ReopenedChildDelegator < BaseDelegator
end

class ReopenedChildDelegator
  include StepA

  def self.f
    [ :reopened_f, super ]
  end
end

module FirstHostConcern
  extend ActiveSupport::Concern

  class_methods do
    def chosen_side
      :first
    end
  end
end

module SecondHostConcern
  extend ActiveSupport::Concern

  class_methods do
    def chosen_side
      :second
    end
  end
end

class MultiOpenHost
  include FirstHostConcern
end

class MultiOpenHost
  include SecondHostConcern
end
"#;

const ROOM_RB: &str = r#"class Room < ApplicationRecord
  has_many :notes
end
"#;

const NOTE_RB: &str = r#"class Note < ApplicationRecord
  belongs_to :room

  class << self
    def total_count
      count + row_count
    end

    private

    def row_count
      count
    end
  end
end
"#;

const ROOM_COUNTER_RB: &str = r#"class RoomCounter
  def self.count_for(room)
    room.notes.total_count
  end
end
"#;

const MATCHABLE_RB: &str = r#"module Matchable
  extend ActiveSupport::Concern

  class_methods do
    def matching
      where(active: true)
    end
  end
end
"#;

const API_KEY_RB: &str = r#"class ApiKey < ApplicationRecord
  include Tokenable
  include StepA
  include StepB

  class << self
    def issue!(label:)
      super(name: label.strip)
    end

    def token_attrs(raw)
      super.merge(last4: raw[-4, 4])
    end

    def transform_value(x = 1)
      __rh_super_block = 7
      super
    end

    def trace_chain
      [ "own" ] + super
    end

    def f
      [ :own_f, super ]
    end

    def other_f
      [ :own_other_f, super ]
    end
  end
end
"#;

const GROUP_RB: &str = r#"class Group < ApplicationRecord
  has_many :members
end
"#;

const MEMBER_RB: &str = r#"class Member < ApplicationRecord
  include Matchable
  belongs_to :group, optional: true
  scope :active, -> { where(active: true) }

  class << self
    def matching
      super
    end
  end
end
"#;

const ROSTER_RB: &str = r#"class Roster
  UnassignedGroup = Data.define(:id) do
    def members
      Member.where(group_id: nil)
    end
  end

  def self.active_names(group)
    group.members.active.order(:name).pluck(:name)
  end

  def self.all_buckets
    Group.order(:name).to_a + [ UnassignedGroup.new(id: nil) ]
  end
end
"#;

const RATING_RB: &str = r#"class Rating < ApplicationRecord
  class << self
    def summary_count
      filtered_rows.count
    end

    def filtered_ratings(filtered)
      filtered ? filtered_rows : all
    end

    def self_matching(filtered)
      filtered ? self.filtered_rows : all
    end

    def forwarded_count
      forward_step
    end

    def scoped_summary(score)
      where(score: score).summary_count
    end

    def scoped_matching(score, filtered)
      where(score: score).filtered_ratings(filtered).count
    end

    def scoped_self_matching(score, filtered)
      where(score: score).self_matching(filtered).count
    end

    def scoped_forwarded(score)
      where(score: score).forwarded_count
    end

    private

    def filtered_rows
      where(kind: "csat")
    end

    def forward_step
      leaf_count
    end

    def leaf_count
      where(kind: "csat").count
    end
  end
end
"#;

const JOB_RB: &str = r#"class Job < ApplicationRecord
  enum :role, { lead: "lead", specialist: "specialist" }, prefix: true, validate: true

  class << self
    def normalized(name)
      clean(name)
    end

    private

    def clean(name)
      name.to_s.strip
    end
  end
end
"#;

const JOB_FORM_RB: &str = r#"class JobForm
  include ActiveModel::Model
  include ActiveModel::Attributes

  attribute :role, :string
  attribute :due_on, :date

  validates :role, inclusion: { in: Job.roles.keys, message: :blank }
end
"#;

const HOME_CONTROLLER_RB: &str = r#"class HomeController < ApplicationController
  def index
  end
end
"#;

const HOME_INDEX_ERB: &str = r#"<%= favicon_link_tag "icon.png", type: "image/png" %>
<%= favicon_link_tag "icon.png", rel: "apple-touch-icon", type: "image/png" %>
<%= favicon_link_tag "icon.png", skip_pipeline: true %>
"#;

const TEST_HELPER_RB: &str = r#"ENV["RAILS_ENV"] ||= "test"
require_relative "../config/environment"
require "rails/test_help"
"#;

const SUITE_TEST_RB: &str = r#"require "test_helper"

class ConcernSuperScopeLoggerTest < ActionDispatch::IntegrationTest
  test "concern class_methods super, private query class methods, union non-model receivers, enum inclusion, date attr, Logger, EnvironmentInquirer, and favicon_link_tag" do
    # 1. Concern class_methods super (both explicit super(...) and bare zsuper)
    key, raw = ApiKey.issue!(label: "  Primary  ")
    assert_equal "Primary", key.name
    assert_equal "tok_abcd1234", key.digest
    assert_equal "1234", key.last4
    assert_equal "abcd1234", raw
    assert_equal :missing, ApiKey.transform_value(2)
    assert_equal 6, ApiKey.transform_value(2) { |n| n * 3 }
    assert_equal [ "own", "B", "A" ], ApiKey.trace_chain
    assert_equal [ :own_f, :tail_f ], ApiKey.f
    assert_equal [ :own_other_f, [ :near_other_f, :tail_other_f ] ], ApiKey.other_f
    assert_equal [ :child_f, :parent_f ], ChildDelegator.f
    assert_equal [ :reopened_f, :parent_f ], ReopenedChildDelegator.f
    assert_equal :second, MultiOpenHost.chosen_side

    # 1b. Association-demanded public class method on untyped owner calling private helper
    room_a = Room.create!(name: "Alpha")
    room_b = Room.create!(name: "Beta")
    Note.create!(room: room_a, body: "One")
    Note.create!(room: room_b, body: "Two")
    Note.create!(room: room_b, body: "Three")
    assert_equal 2, RoomCounter.count_for(room_a)
    refute room_a.notes.respond_to?(:row_count)

    # 2. Private class method with query root called bare from sibling class method
    Rating.create!(kind: "csat", score: 5)
    Rating.create!(kind: "nps", score: 10)
    assert_equal 1, Rating.summary_count
    assert_equal 1, Rating.where(score: 5).summary_count
    assert_equal 0, Rating.where(score: 99).summary_count
    assert_equal 1, Rating.where(score: 5).filtered_ratings(true).count
    assert_equal 0, Rating.where(score: 99).filtered_ratings(true).count
    assert_equal 1, Rating.where(score: 10).filtered_ratings(false).count
    assert_equal 1, Rating.scoped_summary(5)
    assert_equal 0, Rating.scoped_summary(99)
    assert_equal 1, Rating.scoped_matching(5, true)
    assert_equal 0, Rating.scoped_matching(99, true)
    assert_equal 1, Rating.scoped_matching(10, false)
    assert_equal 1, Rating.scoped_self_matching(5, true)
    assert_equal 0, Rating.scoped_self_matching(99, true)
    assert_equal 1, Rating.scoped_forwarded(5)
    assert_equal 0, Rating.scoped_forwarded(99)
    assert_equal 1, Rating.where(score: 5).self_matching(true).count
    assert_equal 0, Rating.where(score: 99).self_matching(true).count
    assert_equal 1, Rating.where(score: 5).forwarded_count
    assert_equal 0, Rating.where(score: 99).forwarded_count
    refute Rating.where(score: 5).respond_to?(:filtered_rows)
    refute Rating.where(score: 5).respond_to?(:forward_step)
    refute Rating.where(score: 5).respond_to?(:leaf_count)

    # 3. Union receiver (Group | Roster::UnassignedGroup) + relation threading across concern super
    g = Group.create!(name: "Core")
    Member.create!(group: g, name: "Alice", active: true)
    Member.create!(group: g, name: "Bob", active: false)
    Member.create!(group: nil, name: "Cara", active: true)
    names = Roster.all_buckets.map { |bucket| Roster.active_names(bucket) }
    assert_equal [ [ "Alice" ], [ "Cara" ] ], names
    assert_equal [ "Alice" ], Member.where(group_id: g.id).matching.pluck(:name)

    # 4. Cross-model Job.roles.keys inclusion + attribute :due_on, :date cast
    good = JobForm.new(role: "lead", due_on: "2026-07-04")
    assert good.valid?
    assert_equal Date.new(2026, 7, 4), good.due_on
    assert_equal Date.new(25, 1, 2), JobForm.new(role: "lead", due_on: "25-01-02").due_on
    assert_equal 42, JobForm.new(role: "lead", due_on: 42).due_on

    bad = JobForm.new(role: "unknown", due_on: "not-a-date")
    refute bad.valid?
    assert_nil bad.due_on

    # 5. Stdlib Logger.new(StringIO.new)
    io = StringIO.new
    log = Logger.new(io)
    log.warn("something happened")
    assert_includes io.string, "something happened"

    # 6. ActiveSupport::EnvironmentInquirer
    prod = ActiveSupport::EnvironmentInquirer.new("production")
    assert prod.production?
    refute prod.local?
    assert_equal "production", prod

    dev = ActiveSupport::EnvironmentInquirer.new("development")
    assert dev.development?
    assert dev.local?

    assert_raises(ArgumentError) { ActiveSupport::EnvironmentInquirer.new("local") }

    # 7. favicon_link_tag in ERB view
    get "/"
    assert_response :success
    assert_includes response.body, 'rel="icon"'
    assert_includes response.body, 'type="image/png"'
    assert_includes response.body, 'rel="apple-touch-icon"'
    assert_includes response.body, 'href="/images/icon.png"'
    refute_includes response.body, 'skip_pipeline'
  end
end
"#;

#[test]
fn cruby_concern_super_scope_visibility_logger_and_date_attr_pass() {
    emit_and_run::empty_app()
        .write("db/schema.rb", SCHEMA)
        .write("config/routes.rb", "Rails.application.routes.draw do\n  root \"home#index\"\nend\n")
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write("app/controllers/home_controller.rb", HOME_CONTROLLER_RB)
        .write("app/views/home/index.html.erb", HOME_INDEX_ERB)
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write("app/models/concerns/tokenable.rb", TOKENABLE_RB)
        .write("app/models/concerns/step_a.rb", STEP_A_RB)
        .write("app/models/concerns/step_b.rb", STEP_B_RB)
        .write("app/models/concerns/matchable.rb", MATCHABLE_RB)
        .write("app/models/api_key.rb", API_KEY_RB)
        .write("app/models/base_delegator.rb", BASE_DELEGATOR_RB)
        .write("app/models/child_delegator.rb", CHILD_DELEGATOR_RB)
        .write("app/models/group.rb", GROUP_RB)
        .write("app/models/member.rb", MEMBER_RB)
        .write("app/models/roster.rb", ROSTER_RB)
        .write("app/models/rating.rb", RATING_RB)
        .write("app/models/job.rb", JOB_RB)
        .write("app/models/job_form.rb", JOB_FORM_RB)
        .write("app/models/room.rb", ROOM_RB)
        .write("app/models/note.rb", NOTE_RB)
        .write("app/models/room_counter.rb", ROOM_COUNTER_RB)
        .write("test/test_helper.rb", TEST_HELPER_RB)
        .write("test/models/concern_super_scope_logger_test.rb", SUITE_TEST_RB)
        .run_tests(&["test/models/concern_super_scope_logger_test.rb"])
        .assert_passes();
}
