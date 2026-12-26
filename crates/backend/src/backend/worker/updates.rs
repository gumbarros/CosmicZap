//! Checks for, downloads, and installs new releases.

use super::*;

impl Worker {
    /// Reports whether this installation can update itself.
    pub(super) fn inspect_update(&self) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            let result = crate::updates::updater()
                .map_err(|error| format!("{error:#}"))
                .and_then(|updater| {
                    if !crate::updates::SIGNED {
                        return Err("Releases are not signed yet; install the new version from its release page".to_owned());
                    }
                    updater.installation().map_err(|reason| reason.to_string())
                });
            let _ = events.send(Event::UpdateSupport(result));
            waker.wake();
        });
    }

    /// Downloads a release, reporting its progress.
    pub(super) fn download_update(
        &self,
        release: crate::updates::Release,
        source: crate::updates::Source,
    ) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            let result = crate::updates::updater()
                .and_then(|updater| {
                    updater
                        .with_source(source)
                        .download(&release, |received, total| {
                            let _ = events.send(Event::UpdateProgress { received, total });
                            waker.wake();
                        })
                })
                .map(Box::new)
                .map_err(|error| format!("{error:#}"));
            let _ = events.send(Event::UpdateDownloaded(result));
            waker.wake();
        });
    }

    /// Hands a downloaded release over to be installed.
    pub(super) fn install_update(
        &self,
        prepared: Box<crate::updates::Prepared>,
        arguments: Vec<String>,
    ) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            let result = crate::updates::updater()
                .and_then(|updater| updater.handoff(*prepared, arguments))
                .map_err(|error| format!("{error:#}"));
            let _ = events.send(Event::UpdateInstalling(result));
            waker.wake();
        });
    }

    /// Asks GitHub whether a newer release exists.
    pub(super) fn check_for_updates(&self) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            match crate::updates::updater().and_then(|updater| updater.check()) {
                Ok(Some(release)) => {
                    let _ = events.send(Event::UpdateAvailable {
                        version: release.version,
                        url: release.url,
                    });
                    waker.wake();
                }
                Ok(None) => log::debug!("this is the newest release"),
                Err(error) => {
                    log::debug!("could not check for a newer release: {error:#}")
                }
            }
        });
    }
}
