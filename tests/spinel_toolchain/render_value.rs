//! The native half of `emit_and_run::render_value`.

use super::render_value_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn a_records_partials_are_a_value_natively() {
    app().run_spin_test(TEST).assert_passes();
}
