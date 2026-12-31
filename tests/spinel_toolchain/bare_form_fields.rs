//! The native half of `emit_and_run::bare_form_fields`.

use super::bare_form_fields_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn a_field_with_no_builder_reads_the_pages_record_natively() {
    app().run_spin_test(TEST).assert_passes();
}
