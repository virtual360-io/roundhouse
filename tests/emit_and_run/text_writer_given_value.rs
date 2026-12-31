//! A model's own writer of a text column is handed what was given, not its text, and what it hands on is cast as it
//! reaches the attribute. Each check runs on Rails too.

#[path = "../support/prerequisite.rs"]
mod prerequisite;

use super::emit_and_run::{Overlay, empty_app};

const SCHEMA: &str = r#"  create_table "notes", force: :cascade do |t|
    t.string "type"
    t.string "title"
    t.text "body"
    t.string "code"
    t.string "plain"
    t.references "note"
  end

  create_table "tickets", primary_key: "number", id: :string, force: :cascade do |t|
    t.string "rank"
    t.string "level"
  end

  create_table "reports", force: :cascade do |t|
    t.string "title"
  end
"#;
const BASE: &str = "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n";
const NOTE: &str = r#"class Note < ApplicationRecord
  GIVEN = []
  include Bodied
  normalizes :code, with: ->(value) { value.strip }

  def self.given = GIVEN.dup.tap { GIVEN.clear }

  attr_reader :answer

  def title=(value)
    GIVEN << value
    @answer = super(value.is_a?(Array) ? value.join(",") : value)
  end

  def code=(value)
    GIVEN << value
    self[:code] = value
  end

  def note_id=(value)
    super
  end
end
"#;
const BODIED: &str = r#"module Bodied
  def body=(value)
    Note::GIVEN << value
    super
  end
end
"#;
/// The writer is the subclass's alone.
const MEMO: &str = r#"class Memo < Note
  def plain=(value)
    Note::GIVEN << value
    super
  end
end
"#;

/// Its key is a text too, and two of its texts are checked as numbers: `level` has no writer of its own.
const TICKET: &str = r#"class Ticket < ApplicationRecord
  attribute :level, :string
  validates :rank, numericality: true
  validates :level, numericality: true, if: :checked?

  def checked? = level == "x"

  def number=(value)
    super
  end

  def rank=(value)
    super
  end
end
"#;

/// On the table its abstract parent names, its columns' writers are generated over that parent's.
const BASE_REPORT: &str = r#"class BaseReport < ApplicationRecord
  self.abstract_class = true
  self.table_name = "reports"

  def title=(value)
    self[:title] = value.to_s
  end
end
"#;
const REPORT: &str = "class Report < BaseReport\nend\n";

const CHECKS: &str = r##"
def check(name, got, want)
  raise "#{name}: got #{got.inspect}, want #{want.inspect}" unless got == want
end

VALUES = { 5 => "5", 1.5 => "1.5", true => "t", false => "f", :sym => "sym", " a " => " a ", nil => nil, { "a" => 1 } => { "a" => 1 }.to_s, [1, 2] => "[1, 2]" }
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
  [[Note, :title], [Note, :body], [Note, :code], [Memo, :plain], [Memo, :title]].each do |model, column|
    VALUES.each do |value, text|
      text = "1,2" if column == :title && value == [1, 2]
      text = text&.strip if column == :code
      Note.given
      note = write.(model, { column => value })
      check "#{model}##{column} by #{way}, given", Note.given, [value]
      check "#{model}##{column} by #{way}, read", [note.public_send(column), note[column], note.reload.public_send(column)], [text] * 3
    end
  end
end

note = Note.create!(title: "5", body: "b")
check "what super answers", [5, true, nil, [1, 2]].map { |value| note.title = value; note.answer }, [5, true, nil, "1,2"]
note.title = "5"
Note.given
note.title = 5
check "the same text is no change", [note.changed?, note.changes], [false, {}]
check "a loaded one", [Note.find(note.id).title, Note.where(id: note.id).map(&:title)], ["5", ["5"]]
note.update!(title: [3, 4], body: "c")
check "beside another", [note.reload.title, note.body, note.saved_changes], ["3,4", "c", {}]

given = +"g"
note = Note.new(title: given, body: given)
read = [note.title, note.body]
note.save!
given << "x"
check "the text it was given, changed after a read", [read, note.title, note.body, note.changed?], [["g", "g"], "g", "g", false]

reply = Note.new(note_id: note.id)
check "a reference is no text", [reply.note_id, reply.tap(&:save!).reload.note_id], [note.id, note.id]
reply.update!(note_id: 5)
check "nor in update!", reply.note_id, 5

ticket = Ticket.new
ticket.update!(number: 5, rank: 7, level: true)
check "a key", [ticket.number, ticket.rank, Ticket.first == ticket], ["5", "7", true]
ticket.rank << "x"
check "a number changed in place", ticket.valid?, false
ticket.rank = "x"
check "no number", ticket.valid?, false
ticket.update!(rank: 8)
check "a number again", [ticket.rank, ticket.reload.rank], ["8", "8"]
check "a declared one", [ticket.level, ticket.reload.level], ["t", "t"]

report = Report.create!
report.update!(title: true)
check "over its parent's", report.reload.title, "true"
report.title = false
check "and assigned", report.tap(&:save!).reload.title, "false"
"##;

fn app() -> Overlay {
    empty_app()
        .write("db/schema.rb", &format!("ActiveRecord::Schema[8.1].define(version: 1) do\n{SCHEMA}end\n"))
        .write("app/models/application_record.rb", BASE)
        .write("app/models/concerns/bodied.rb", BODIED)
        .write("app/models/note.rb", NOTE)
        .write("app/models/memo.rb", MEMO)
        .write("app/models/ticket.rb", TICKET)
        .write("app/models/base_report.rb", BASE_REPORT)
        .write("app/models/report.rb", REPORT)
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
}

#[test]
fn a_text_writer_is_handed_what_was_given() {
    app().run_ruby(CHECKS).assert_passes();
}

#[test]
fn a_text_writer_is_handed_the_same_on_rails() {
    let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/rails_oracle.rb");
    let script = format!(
        r#"require {helper:?}
unless RailsOracle.available?("activerecord", sqlite3: ">= 2.9")
  warn "skipping the text writer oracle: #{{RailsOracle.label}} needs activerecord and sqlite3"
  exit 77
end
RailsOracle.activate("activerecord", sqlite3: ">= 2.9")
require "active_record"
ActiveRecord::Base.establish_connection(adapter: "sqlite3", database: ":memory:")
ActiveRecord::Schema.verbose = false
ActiveRecord::Schema.define do
{SCHEMA}end
{BASE}{BODIED}{NOTE}{MEMO}{TICKET}{BASE_REPORT}{REPORT}{CHECKS}"#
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
