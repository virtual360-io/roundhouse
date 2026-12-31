//! A model's own writer of a date, datetime or time column is called by `new`, `update` and the other writes that go
//! through a writer, and its `super` stores what it is handed and answers it. `CHECKS` runs on Rails too.

#[path = "../support/prerequisite.rs"]
mod prerequisite;

use super::emit_and_run::{Overlay, empty_app};

const SCHEMA: &str = r#"  create_table "notes", force: :cascade do |t|
    t.string "type"
    t.date "day"
    t.datetime "seen_at"
    t.time "clock"
    t.date "moved_on"
    t.date "signed_on"
    t.date "due_on"
    t.date "must_on", default: "2020-01-01", null: false
    t.date "fixed_on"
    t.date "hidden_on"
  end
  create_table "cards", force: :cascade do |t|
    t.date "day"
  end
"#;
const BASE: &str = "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n";
const NOTE: &str = r#"class Note < ApplicationRecord
  GIVEN = []
  include Signed
  attr_readonly :fixed_on

  def self.given = GIVEN.dup.tap { GIVEN.clear }

  attr_reader :answer

  def day=(value)
    GIVEN << value
    @answer = super
  end

  def seen_at=(value)
    GIVEN << value
    super(value)
  end

  def clock=(value)
    GIVEN << value
    super
  end

  def moved_on=(value)
    GIVEN << value
    self[:moved_on] = value
  end

  def must_on=(value)
    GIVEN << value
    super(value || "2021-01-01")
  end

  def fixed_on=(value)
    self[:fixed_on] = value if new_record?
  end

  private

  def hidden_on=(value)
    super
  end
end
"#;
const SIGNED: &str = r#"module Signed
  attr_reader :signed

  def signed_on=(value)
    Note::GIVEN << value
    @signed = super
  end
end
"#;
/// The writer is the subclass's alone.
const MEMO: &str = r#"class Memo < Note
  def due_on=(value)
    Note::GIVEN << value
    super
  end
end
"#;/// The app clones it.
const CARD: &str = r#"class Card < ApplicationRecord
  alias_attribute :due, :day

  def copy = clone

  def day=(value)
    self[:day] = value
  end
end
"#;

const CHECKS: &str = r##"
def check(name, got, want)
  raise "#{name}: got #{got.inspect}, want #{want.inspect}" unless got == want
end

TEXT = "2026-01-02 03:04:05"
VALUES = [TEXT, Time.utc(2026, 1, 2, 3, 4, 5), nil]
DAY = [Date.new(2026, 1, 2), Date.new(2026, 1, 2), nil]
AT = [Time.utc(2026, 1, 2, 3, 4, 5), Time.utc(2026, 1, 2, 3, 4, 5), nil]
CLOCK = [Time.utc(2000, 1, 1, 3, 4, 5), Time.utc(2000, 1, 1, 3, 4, 5), nil]
COLUMNS = [[Note, :day, DAY], [Note, :seen_at, AT], [Note, :clock, CLOCK], [Note, :moved_on, DAY], [Note, :signed_on, DAY],
           [Memo, :due_on, DAY], [Memo, :day, DAY], [Note, :must_on, [DAY[0], DAY[1], Date.new(2021, 1, 1)]]]
WAYS = {
  "new" => ->(model, given) { model.new(given).tap(&:save!) },
  "create!" => ->(model, given) { model.create!(given) },
  "assign_attributes" => ->(model, given) { model.create!.tap { |note| note.assign_attributes(given) }.tap(&:save!) },
  "update" => ->(model, given) { model.create!.tap { |note| note.update(given) } },
  "update!" => ->(model, given) { model.create!.tap { |note| note.update!(given) } },
  "update! by String" => ->(model, given) { model.create!.tap { |note| note.update!(given.transform_keys(&:to_s)) } },
  "update_attribute" => ->(model, given) { model.create!.tap { |note| given.each { |name, value| note.update_attribute(name, value) } } },
}
WAYS.each do |way, write|
  COLUMNS.each do |model, column, wants|
    VALUES.zip(wants).each do |value, want|
      Note.given
      note = write.(model, { column => value })
      check "#{model}##{column} by #{way}, given", Note.given, [value]
      check "#{model}##{column} by #{way}, read", note.public_send(column), want if value.is_a?(String)
      check "#{model}##{column} by #{way}, stored", note.reload.public_send(column), want
      check "#{model}##{column} by #{way}, loading", Note.given, []
    end
  end
end

note = Note.create!(day: TEXT, signed_on: TEXT)
check "what super answers", [note.answer, note.signed], [TEXT, TEXT]
check "read before", note.day, DAY[0]
note.day = "2026-02-03"
check "read again", [note.day, note.changed?], [Date.new(2026, 2, 3), true]
Note.given
note.update_columns(day: "2026-03-04")
note[:day] = "2026-04-05"
check "past the writer", [note.day, Note.given], [Date.new(2026, 4, 5), []]

given = VALUES[1]
check "what a private one's super answers", [note.send(:hidden_on=, given).equal?(given), note.hidden_on], [true, DAY[0]]

note = Note.create!(fixed_on: TEXT)
note.update!(fixed_on: "2026-05-06", day: TEXT)
check "a readonly one its writer leaves alone", [note.reload.fixed_on, note.day], [DAY[0], DAY[0]]

card = Card.create!(day: TEXT)
card.copy.update!(day: "2026-05-06")
part = Card.select(:id).find(card.id)
part.day = TEXT
check "a cloned model's", [card.day, card.reload.day, part.day], [Date.new(2026, 5, 6), Date.new(2026, 5, 6), DAY[0]]
"##;

const CONTROLLER: &str = r#"class NotesController < ApplicationController
  skip_forgery_protection

  def create
    show(Note.new(note_params))
  end

  def change
    show(Note.create!.tap { |note| note.update!(note_params) })
  end

  private

  def show(note)
    render plain: [Note.given.size, note.day, note.seen_at&.utc&.strftime("%F %T"), note.signed_on, note.hidden_on].join("|")
  end

  def note_params
    params.require(:note).permit(:day, :seen_at, :signed_on, :hidden_on)
  end
end
"#;
const POSTS: &str = r##"
FORMS = {
  "note[day]=2026-01-02&note[seen_at]=2026-01-02+03:04:05&note[signed_on]=2026-01-03" => "3|2026-01-02|2026-01-02 03:04:05|2026-01-03|",
  "note[day(1i)]=2026&note[day(2i)]=1&note[day(3i)]=2" => "1|2026-01-02|||",
  "note[hidden_on(1i)]=2026&note[hidden_on(2i)]=1&note[hidden_on(3i)]=2" => "0||||2026-01-02",
  "note[day]=" => "1||||",
}
["/notes", "/notes/change"].product(FORMS.to_a).each do |path, (body, want)|
  env = { "REQUEST_METHOD" => "POST", "PATH_INFO" => path, "QUERY_STRING" => "", "REMOTE_ADDR" => "127.0.0.1",
          "HTTP_HOST" => "localhost", "CONTENT_TYPE" => "application/x-www-form-urlencoded",
          "CONTENT_LENGTH" => body.bytesize.to_s, "rack.input" => StringIO.new(body) }
  Note.given
  status, _headers, out = Main.run_rack(env)
  text = +""
  out.each { |part| text << part }
  raise "#{path} #{body}: got #{status} #{text.inspect}, want #{want.inspect}" unless [status, text] == [200, want]
end
"##;

fn app() -> Overlay {
    empty_app()
        .write("db/schema.rb", &format!("ActiveRecord::Schema[8.1].define(version: 1) do\n{SCHEMA}end\n"))
        .write("app/models/application_record.rb", BASE)
        .write("app/models/concerns/signed.rb", SIGNED)
        .write("app/models/note.rb", NOTE)
        .write("app/models/memo.rb", MEMO)
        .write("app/models/card.rb", CARD)
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/notes_controller.rb", CONTROLLER)
        .write("config/routes.rb", "Rails.application.routes.draw do\n  post \"/notes\", to: \"notes#create\"\n  post \"/notes/change\", to: \"notes#change\"\nend\n")
}

#[test]
fn a_temporal_writer_is_called_by_every_write() {
    app().run_ruby(CHECKS).assert_passes();
}

#[test]
fn a_temporal_writer_is_called_with_a_requests_params() {
    app().run_ruby(POSTS).assert_passes();
}

#[test]
fn a_temporal_writer_is_called_the_same_on_rails() {
    let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/rails_oracle.rb");
    let script = format!(
        r#"require {helper:?}
unless RailsOracle.available?("activerecord", sqlite3: ">= 2.9")
  warn "skipping the temporal writer oracle: #{{RailsOracle.label}} needs activerecord and sqlite3"
  exit 77
end
RailsOracle.activate("activerecord", sqlite3: ">= 2.9")
require "active_record"
ActiveRecord::Base.establish_connection(adapter: "sqlite3", database: ":memory:")
ActiveRecord::Schema.verbose = false
ActiveRecord.raise_on_assign_to_attr_readonly = true
ActiveRecord::Schema.define do
{SCHEMA}end
{BASE}{SIGNED}{NOTE}{MEMO}{CARD}{CHECKS}"#
    );
    let Some(out) = prerequisite::output_of(std::process::Command::new("ruby").args(["-e", &script])) else {
        return;
    };
    if out.status.code() == Some(77) {
        prerequisite::missing(String::from_utf8_lossy(&out.stderr).trim());
        return;
    }
    assert!(out.status.success(), "stderr:\n{}", String::from_utf8_lossy(&out.stderr));
}
