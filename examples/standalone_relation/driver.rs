// Test host for the emitted unit. All model and SQL inputs are fixed fixtures.
use std::{cell::RefCell, process::Command, rc::Rc};

struct ActiveRecord;
impl ActiveRecord {
    fn adapter() -> Self {
        Self
    }
    fn escape_value(&self, n: i64) -> String {
        n.to_string()
    }
    fn quote_column_name(&self, name: String) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

#[derive(Clone, Default)]
pub struct ModelDescriptor<M> {
    read: Option<Rc<dyn Fn(String) -> Vec<M>>>,
}
impl<M> ModelDescriptor<M> {
    fn primary_key(&self) -> String {
        "id".into()
    }
    fn _table_sql(&self) -> String {
        "entries".into()
    }
    fn _columns_sql(&self) -> String {
        "id, title, subtitle, published, rank".into()
    }
    fn _hydrate_all(&self, sql: String) -> Vec<M> {
        self.read.as_ref().unwrap()(sql)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Article(i64, String, Option<String>, bool, i64);

fn sqlite(sql: &str) -> String {
    let mut command = Command::new("sqlite3");
    if std::env::args().nth(2).as_deref() == Some("reverse") {
        command.args(["-cmd", "PRAGMA reverse_unordered_selects=ON"]);
    }
    let result =
        command.args(["-batch", "-noheader", "-nullvalue", "NULL", "entries.db", sql]).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    String::from_utf8(result.stdout).unwrap()
}

fn main() {
    let statements = Rc::new(RefCell::new(Vec::new()));
    let log = statements.clone();
    let expected = Article(7, "draft".into(), None, false, 0);
    let sample = expected.clone();
    let live = std::env::args().nth(1).as_deref() == Some("sqlite");
    let model = ModelDescriptor {
        read: Some(Rc::new(move |sql| {
            log.borrow_mut().push(sql.clone());
            println!("{sql}");
            if !live {
                return vec![sample.clone()];
            }
            // The fixture uses plain text without separators or a literal NULL.
            sqlite(&sql)
                .lines()
                .map(|line| {
                    let fields: Vec<_> = line.split('|').collect();
                    let [id, title, subtitle, published, rank] = fields.as_slice() else { panic!("{line}") };
                    Article(
                        id.parse().unwrap(),
                        title.to_string(),
                        (*subtitle != "NULL").then(|| subtitle.to_string()),
                        *published == "1",
                        rank.parse().unwrap(),
                    )
                })
                .collect()
        })),
    };
    let mut root: Relation<Article> = Relation::new(model);
    let mut filtered = root.r#where("id = ?", vec![7]);
    let mut scoped = filtered.r#where("rank >= ? AND rank < ?", vec![-1, 1]);
    assert!(statements.borrow().is_empty());
    assert_eq!(scoped.first(), Some(expected.clone()));
    assert_eq!(statements.borrow().len(), 1);
    assert_eq!(
        statements.borrow()[0],
        r#"SELECT id, title, subtitle, published, rank FROM "entries" WHERE (id = 7) AND (rank >= -1 AND rank < 1) ORDER BY "entries"."id" ASC LIMIT 1"#
    );
    if !live {
        return;
    }
    let mut missing = root.r#where("id = ?", vec![9]);
    assert_eq!(missing.first(), None);
    assert_eq!(missing.to_a(), []);
    assert_eq!(missing.first(), None);
    assert_eq!(statements.borrow().len(), 3);
    let mut all = root.r#where("id >= ?", vec![7]);
    assert_eq!(all.first(), Some(expected.clone()));
    let mut loaded = all.to_a();
    assert!(!statements.borrow().last().unwrap().contains("ORDER BY"));
    let cached = loaded.clone();
    loaded.sort_by_key(|row| row.0);
    assert_eq!(loaded, [expected, Article(8, "post".into(), Some("sub".into()), true, 2)]);
    loaded.clear();
    assert_eq!(all.first().as_ref(), cached.first());
    assert_eq!(all.to_a(), cached);
    assert_eq!(statements.borrow().len(), 5);
    sqlite("UPDATE entries SET title='edited' WHERE id=7");
    assert_eq!(filtered.first().unwrap().1, "edited");
    let mut fresh = root.r#where("id = ?", vec![7]);
    assert_eq!(fresh.first().unwrap().1, "edited");
    assert_eq!(statements.borrow().len(), 7);
    // Roundhouse's original Ruby Relation rereads on a repeated first.
    // Rails caches that particular call on the same relation instance.
    assert_eq!(scoped.first().unwrap().1, "edited");
    assert_eq!(statements.borrow().len(), 8);
}
