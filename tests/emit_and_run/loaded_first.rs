//! The Ruby lane of `support/loaded_first.rs`.

use super::loaded_first_contract::{SCRIPT, app};

#[test]
fn first_on_a_loaded_relation_answers_its_own_record() {
    app().run_ruby(SCRIPT).assert_passes();
}

#[path = "../support/prerequisite.rs"]
mod prerequisite;

// Make an unordered scan visit the highest id first. The same probe runs
// against the emitted application and Active Record itself.
const UNLOADED: &str = r#"
[20, 10, 30].each { |score| Story.create!(score: score) }
Story.connection.execute("PRAGMA reverse_unordered_selects = ON")
rows = Story.where("score > 0")
before = rows.to_sql
raise "first" unless rows.first.id == 1 && rows.first!.id == 1
raise "count" unless rows.first(2).map(&:id) == [1, 2]
raise "offset" unless rows.offset(1).first.id == 2
raise "limits" unless rows.limit(1).first(2).map(&:id) == [1] && rows.limit(0).first.nil?
raise "explicit" unless rows.order(:score).first.id == 2
raise "leaked order" unless rows.to_sql == before
raise "take" unless rows.take.id == 3
raise "class take" unless Story.take.id == 3 && Story.take!.id == 3
raise "class first" unless Story.first.id == 1 && Story.first!.id == 1
raise "find_by" unless rows.find_by("score > ?", 0).id == 3 && Story.find_by("score > 0").id == 3
raise "keyword" unless Story.find_by!(score: [20, 30]).id == 3
raise "hash" unless rows.find_by({score: [20, 30]}).id == 3
# Load a fresh relation so Rails has no memoized first from an earlier read.
loaded = Story.where("score > 0").load
raise "loaded" unless loaded.first.id == 3 && loaded.first(2).map(&:id) == [3, 2]
def Story.primary_key = "score"
raise "custom" unless Story.all.first.score == 10 && Story.all.first(2).map(&:score) == [10, 20]
"#;

#[test]
fn first_orders_only_the_unloaded_read_by_primary_key() {
    // Keep the existing keyless behavior. Rails 8.1 deprecates this fallback.
    let keyless = r#"
def Story.primary_key = nil
raise "keyless" unless Story.all.first.score == 30 && Story.all.first(2).map(&:score) == [30, 10]
"#;
    app()
        .run_ruby(&format!("{UNLOADED}{keyless}"))
        .assert_passes();
}

#[test]
fn check_unloaded_first_against_rails() {
    let helper =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/rails_oracle.rb");
    let script = format!(
        r#"require {helper:?}
exit 77 unless RailsOracle.available?("activerecord", sqlite3: ">= 2.9")
RailsOracle.activate("activerecord", sqlite3: ">= 2.9")
require "active_record"
ActiveRecord::Base.establish_connection(adapter: "sqlite3", database: ":memory:")
ActiveRecord::Base.connection.create_table(:stories) {{ |t| t.integer :score }}
class Story < ActiveRecord::Base; end
{UNLOADED}"#
    );
    let output = std::process::Command::new("ruby")
        .args(["-e", &script])
        .output()
        .expect("Rails oracle");
    if output.status.code() == Some(77) {
        prerequisite::missing("Active Record and sqlite3 are required for the first oracle");
        return;
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
