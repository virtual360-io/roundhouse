use super::collection_counter_app::{TEST, app};

#[test]
fn a_collection_s_partial_reads_its_element_s_place() {
    app().run_test(TEST).assert_passes();
}
