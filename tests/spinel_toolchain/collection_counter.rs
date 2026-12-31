//! The native half of `emit_and_run::collection_counter`.

use super::collection_counter_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn a_collection_s_partial_reads_its_element_s_place_natively() {
    app().run_spin_test(TEST).assert_passes();
}
