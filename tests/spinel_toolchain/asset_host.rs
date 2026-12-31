//! The Spinel lane of `emit_and_run::asset_host`.

use super::asset_host_app::{TEST, app};

#[test]
#[ignore = "requires the Spinel toolchain, run in its CI lane"]
fn every_asset_is_written_on_the_host_on_spinel() {
    app().run_spin_test(TEST).assert_passes();
}
