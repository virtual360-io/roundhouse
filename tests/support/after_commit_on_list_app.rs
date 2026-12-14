//! `after_commit … on: [:create, :update]` fires on each lifecycle it lists, beside the same lifecycle's other commit
//! callbacks in their declared order, as ActiveRecord 8.1.4.1 does; a create the transaction then updated commits as
//! its create. Shared by `emit_and_run::after_commit_on_list` (ruby) and the Spinel lane.

use super::emit_and_run;

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .edit(
            "app/models/article.rb",
            "  validates :title, presence: true\n",
            "  validates :title, presence: true\n  attr_accessor :flag\n  after_commit :log_a, on: %i[create update]\n  after_update_commit :log_u\n  after_commit :log_d, on: [:destroy]\n  after_commit :log_cd, on: %i[create destroy], if: :flag?\n  after_commit :log_c1, on: %i[create]\n\n  def flag?\n    flag == true\n  end\n\n  def log_a = CommitLog.entries << \"a\"\n  def log_u = CommitLog.entries << \"u\"\n  def log_d = CommitLog.entries << \"d\"\n  def log_cd = CommitLog.entries << \"cd\"\n  def log_c1 = CommitLog.entries << \"c1\"\n",
        )
        .write(
            "app/models/commit_log.rb",
            "class CommitLog\n  def self.entries\n    @entries ||= []\n  end\n\n  def self.run\n    out = []\n    x = Article.create!(title: \"t\", body: \"long enough body\")\n    out << entries.join(\",\")\n    entries.clear\n    x.update!(title: \"t2\")\n    out << entries.join(\",\")\n    entries.clear\n    x.flag = true\n    Article.transaction do\n      y = Article.create!(title: \"n\", body: \"long enough body\")\n      y.flag = true\n      y.update!(title: \"n2\")\n    end\n    out << entries.join(\",\")\n    entries.clear\n    x.destroy!\n    out << entries.join(\",\")\n    out\n  end\nend\n",
        )
}

/// What ActiveRecord 8.1.4.1 logs for the same models.
pub const SCRIPT: &str = r#"got = CommitLog.run
want = ["a,c1", "a,u", "a,cd,c1", "d,cd"]
raise "got #{got.inspect}" unless got == want
puts "after_commit on list passed"
"#;
