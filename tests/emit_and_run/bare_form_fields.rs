use super::bare_form_fields_app::{TEST, app};

#[test]
fn a_field_with_no_builder_reads_the_pages_record() {
    app().run_test(TEST).assert_passes();
}
