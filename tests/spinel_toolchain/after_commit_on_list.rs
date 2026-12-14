//! The native half of `emit_and_run::after_commit_on_list`.

use super::after_commit_on_list_app::{SCRIPT, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn an_after_commit_on_list_fires_on_each_lifecycle_it_names_natively() {
    let run = app().run_spinel_with_db(SCRIPT);
    run.assert_passes();
    assert!(run.stdout.contains("after_commit on list passed"), "{}", run.stdout);
}
