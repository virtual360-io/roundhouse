use super::after_commit_on_list_app::{SCRIPT, app};

#[test]
fn an_after_commit_on_list_fires_on_each_lifecycle_it_names() {
    let run = app().run_ruby(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("after_commit on list passed"), "{}", run.stdout);
}
