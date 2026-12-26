//! Local sticker packs.

use super::*;

impl Worker {
    /// Creates an empty local sticker pack under the given name.
    pub(super) fn create_sticker_pack(&mut self, name: String) {
        match super::super::sticker_store::create_local_pack(
            &self.packs_dir(),
            &name,
            crate::util::now(),
        ) {
            Ok(_) => self.emit_stickers(),
            Err(error) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not create the pack: {error}")
                    .replace("{error}", &sticker_failure(self.locale, &error)),
            )),
        }
    }

    /// Files a sticker into a local pack, or takes it out.
    pub(super) fn set_sticker_pack(&mut self, pack: PathBuf, sticker: PathBuf, member: bool) {
        // Restrict changes to folders in the pack directory.
        let root = self.packs_dir();
        if pack.starts_with(&root) && pack != root {
            if let Err(error) = super::super::sticker_store::set_member(&pack, &sticker, member) {
                log::warn!("could not file a sticker in its pack: {error}");
            }
            self.emit_stickers();
        }
    }
}
