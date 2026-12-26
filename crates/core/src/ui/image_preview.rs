//! Naming rules for saving a picture or video from the viewer.
use std::path::Path;

/// The name Save as offers for the file on screen: its kind and send time, as
/// the message menu names it, else the file's own name.
pub fn save_name(path: &Path, video: bool, sent: Option<i64>, fallback: &str) -> String {
    let kind = if video { "Video" } else { "Image" };
    sent.and_then(|sent| crate::util::saved_file_name(kind, sent, path))
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(fallback)
                .to_owned()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The viewer's Save as names a photo or clip by its kind and send time, as
    /// the message menu does, and keeps the file's own name only when it has
    /// no time to go by (#801).
    #[test]
    fn the_viewer_names_a_saved_copy_by_kind_and_send_time() {
        let _clock = crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
            now: 0,
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let sent = 1_786_046_869; // 2026-08-06 at 20.07.49 UTC
        let photo = Path::new("/cache/media/15550101234_s_whatsapp_net-AB1C23.jpg");
        assert_eq!(
            save_name(photo, false, Some(sent), "image.png"),
            "WhatsApp Image 2026-08-06 at 20.07.49.jpg"
        );
        let clip = Path::new("/cache/media/15550101234_s_whatsapp_net-AB1C23.mp4");
        assert_eq!(
            save_name(clip, true, Some(sent), "attachment"),
            "WhatsApp Video 2026-08-06 at 20.07.49.mp4"
        );
        assert_eq!(
            save_name(photo, false, None, "image.png"),
            "15550101234_s_whatsapp_net-AB1C23.jpg"
        );
        assert_eq!(
            save_name(Path::new("/"), false, None, "image.png"),
            "image.png"
        );
    }
}
