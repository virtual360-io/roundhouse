//! The native half of `emit_and_run::rendered_builder`.

use super::rendered_builder_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn a_rendered_builder_shows_its_form_natively() {
    app().run_spin_test(TEST).assert_passes();
}
