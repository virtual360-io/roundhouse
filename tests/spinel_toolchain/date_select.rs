//! The native half of `emit_and_run::date_select`.

use super::date_select_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn date_selects_are_rails_natively() {
    app().run_spin_test(TEST).assert_passes();
}
