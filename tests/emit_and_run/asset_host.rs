//! The Ruby lane of `support/asset_host_app.rs`.

use super::asset_host_app::{TEST, app};

#[test]
fn every_asset_is_written_on_the_host() {
    app().run_test(TEST).assert_passes();
}
