//! Reads, samples and writes pictures for the picture editor.

use super::*;

impl Worker {
    /// Scales a pasted picture down for its preview.
    pub(super) fn prepare_picture_preview(
        &mut self,
        target: crate::model::AttachmentId,
        width: usize,
        height: usize,
        rgba: Arc<Vec<u8>>,
    ) {
        let commands = self.commands.clone();
        tokio::task::spawn_blocking(move || {
            let image = super::super::picture_edit::preview(width, height, &rgba);
            let _ = commands.send(Command::PicturePreviewReady { target, image });
        });
    }

    /// Reads a staged picture and its size.
    pub(super) fn inspect_picture(&mut self, target: crate::model::AttachmentId, path: PathBuf) {
        let commands = self.commands.clone();
        tokio::task::spawn_blocking(move || {
            let result = std::fs::read(&path)
                .map_err(|error| error.to_string())
                .and_then(super::super::picture_edit::inspect);
            let _ = commands.send(Command::PictureInspected { target, result });
        });
    }

    /// Reads the colours a pixelated region of the picture is painted in.
    pub(super) fn sample_picture(
        &mut self,
        target: crate::model::AttachmentId,
        origin: crate::model::PictureOrigin,
    ) {
        let commands = self.commands.clone();
        tokio::task::spawn_blocking(move || {
            let result = super::super::picture_edit::sample(&origin);
            let _ = commands.send(Command::PictureSampled { target, result });
        });
    }

    /// Writes the edited picture to the media cache.
    pub(super) fn apply_picture_edit(
        &mut self,
        target: crate::model::AttachmentId,
        origin: crate::model::PictureOrigin,
    ) {
        let commands = self.commands.clone();
        let dir = self.dirs.media_cache_dir().join("edited");
        tokio::task::spawn_blocking(move || {
            let result = super::super::picture_edit::write(&origin, &dir);
            let _ = commands.send(Command::PictureEdited { target, result });
        });
    }
}
