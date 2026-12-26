//! Chat labels.

use super::*;

impl Worker {
    /// Every label in creation order, so the UI can draw tabs and menus.
    pub(super) fn emit_labels(&self) {
        match self.archive.labels() {
            Ok(labels) => self.emit(Event::Labels(labels)),
            Err(error) => log::warn!("could not list labels: {error}"),
        }
    }

    /// Creates a label. The app refuses a full set or a taken name first,
    /// in the user's language; the archive checks again and says nothing.
    pub(super) fn create_label(&mut self, name: String, color_hex: String) {
        match self
            .archive
            .create_label(&name, &color_hex, crate::util::now())
        {
            Ok(Some(_)) => self.emit_labels(),
            Ok(None) => log::info!("label not created: full, empty, or taken"),
            Err(error) => log::warn!("could not create label: {error}"),
        }
    }
}
