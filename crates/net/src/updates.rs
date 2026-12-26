//! Self-update from GitHub releases, through fastframe-update.
//!
//! The crate checks for a newer release, refuses package-managed copies,
//! downloads and verifies the update against the publisher signature, and
//! hands it to a helper that installs it and rolls back if it does not start.
//! CosmicZap keeps its names, its key, its proxy and its interface.

pub use fastframe_update::{
    CHECK_INTERVAL, DownloadState, Installation, Kind, Prepared, Release, Source, Unsupported,
    Updater,
};
use fastframe_update::{ReqwestTransport, UpdateConfig};

/// CosmicZap's releases. They are not signed yet, so a newer one is announced
/// and never installed from here: see [`SIGNED`].
pub const CONFIG: UpdateConfig = UpdateConfig::new(
    "gumbarros/CosmicZap",
    "CosmicZap",
    "cosmiczap",
    env!("CARGO_PKG_VERSION"),
);

/// Whether releases carry a publisher signature. Without one a download could
/// only be checked against a checksum served beside it, which is not enough to
/// replace the running program.
pub const SIGNED: bool = false;

/// An updater on the proxy-aware reqwest client.
pub fn updater() -> anyhow::Result<Updater> {
    crate::proxy::https_ready();
    let mut builder = reqwest::blocking::Client::builder();
    if let Some(proxy) = crate::proxy::reqwest_proxy().map_err(anyhow::Error::msg)? {
        builder = builder.proxy(proxy);
    }
    Ok(Updater::new(CONFIG, ReqwestTransport::new(builder)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_config_is_valid() {
        CONFIG.validate().unwrap();
        assert_eq!(CONFIG.current_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(CONFIG.slug, "cosmiczap");
    }

    #[test]
    fn the_updater_starts_on_github() {
        assert!(updater().unwrap().source().is_github());
    }
}
