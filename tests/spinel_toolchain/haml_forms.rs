//! The native half of `emit_and_run::haml_forms`.

use super::haml_forms_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn hamls_forms_answer_as_the_gem_does_natively() {
    app().run_spin_test(TEST).assert_passes();
}
