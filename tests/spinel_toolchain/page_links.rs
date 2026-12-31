//! The native half of `emit_and_run::page_links`.

use super::page_links_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn the_links_to_the_pages_beside_are_kaminari_s_natively() {
    app().run_spin_test(TEST).assert_passes();
}
