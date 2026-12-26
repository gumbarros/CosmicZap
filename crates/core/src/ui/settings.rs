//! Shared settings labels and device choices.
use crate::app::App;
use crate::calls::DeviceKind;
use crate::i18n::Locale;
use crate::settings::WallpaperColor;
use std::borrow::Cow;

/// The settings search field, which Ctrl+F focuses on this page.
pub const SEARCH_ID: &str = "settings-search";

/// A settings string with its English source, so the search finds a
/// translated setting by either wording.
#[derive(Clone, Debug, Default)]
pub struct Text {
    pub shown: Cow<'static, str>,
    pub source: Cow<'static, str>,
}

impl From<&'static str> for Text {
    fn from(text: &'static str) -> Self {
        Self {
            shown: text.into(),
            source: text.into(),
        }
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self {
            source: text.clone().into(),
            shown: text.into(),
        }
    }
}

/// Translates a settings string and keeps its English source for the search.
fn translated(locale: Locale, source: &'static str) -> Text {
    Text {
        shown: crate::i18n::gettext(locale, source),
        source: source.into(),
    }
}

/// What the Theme row says: the themes' status or the Omarchy line, then,
/// with several accounts linked, that each keeps its own theme.
pub fn theme_detail(
    locale: Locale,
    status: Option<crate::theme::palettes::Status>,
    omarchy: bool,
    accounts: usize,
) -> Text {
    let detail = if let Some(status) = status {
        theme_status(locale, status)
    } else if omarchy {
        translated(locale, "Follow system uses your Omarchy colours.")
    } else {
        Text::default()
    };
    if accounts < 2 {
        return detail;
    }
    // Said after whatever else the row says, never instead of it.
    let note = translated(locale, "Each account keeps its own theme.");
    let join = |first: &str, note: &str| {
        if first.is_empty() {
            note.to_owned()
        } else {
            format!("{first} {note}")
        }
    };
    Text {
        shown: join(&detail.shown, &note.shown).into(),
        source: join(&detail.source, &note.source).into(),
    }
}

/// What the theme setting says under it while the catalogue loads or when
/// something went wrong. Each message is asked for by itself, so every
/// language can say it its own way, and through `translated`, so that the
/// search keeps its English words.
fn theme_status(locale: Locale, status: crate::theme::palettes::Status) -> Text {
    use crate::theme::palettes::{Problem, Status};
    match status {
        Status::Loading => translated(locale, "Loading local themes…"),
        Status::SelectedUnavailable => translated(
            locale,
            "The selected theme is unavailable. Keeping the last usable appearance. See the log for details.",
        ),
        Status::Problem(Problem::Unreadable) => translated(
            locale,
            "The themes folder could not be read. See the log for details.",
        ),
        Status::Problem(Problem::TooManyEntries) => translated(
            locale,
            "The themes folder has more than 512 entries. Keep fewer files there to list the custom palettes.",
        ),
        Status::Problem(Problem::TooManyThemes) => translated(
            locale,
            "Only 128 custom palettes can be listed. Keep fewer JSON files in the themes folder to see the rest.",
        ),
        Status::Problem(Problem::OmarchyUnreadable) => translated(
            locale,
            "The Omarchy palette could not be loaded. Keeping the last usable appearance. See the log for details.",
        ),
        Status::Problem(Problem::LoaderFailed) => translated(
            locale,
            "Custom themes could not be loaded. Run cosmiczap reload-themes to try again.",
        ),
    }
}

/// A wallpaper colour's name in the interface language.
pub fn wallpaper_label(locale: Locale, color: WallpaperColor) -> String {
    match color {
        WallpaperColor::Theme => {
            crate::i18n::pgettext(locale, "wallpaper colour", "Theme").into_owned()
        }
        color => color.label().to_owned(),
    }
}

/// The devices of one kind the machine reports, as `(id, name)`.
pub fn listed_devices(app: &App, kind: DeviceKind) -> Vec<(String, String)> {
    let list = &app.call_devices;
    match kind {
        DeviceKind::Microphone => list
            .microphones
            .iter()
            .map(|device| (device.id.clone(), device.label.clone()))
            .collect(),
        DeviceKind::Speaker => list
            .speakers
            .iter()
            .map(|device| (device.id.clone(), device.label.clone()))
            .collect(),
        DeviceKind::Camera => list
            .cameras
            .iter()
            .map(|device| (device.id.clone(), device.label.clone()))
            .collect(),
    }
}

/// What a device picker shows for the current choice: the device's name, the
/// default, or, for a device that is not plugged in now, the name saved when
/// it was picked or last seen (its id, for a choice saved before names were)
/// and that it is not connected.
pub fn device_label(
    locale: Locale,
    devices: &crate::settings::DevicePreferences,
    kind: DeviceKind,
    listed: &[(String, String)],
) -> String {
    let Some(id) = devices.get(kind) else {
        return default_device_label(locale, kind);
    };
    if let Some((_, name)) = listed.iter().find(|(known, _)| known == id) {
        return name.clone();
    }
    let saved = devices.name(kind).unwrap_or(id).to_owned();
    // An empty list means discovery has not answered yet, not that nothing is
    // plugged in.
    if listed.is_empty() {
        return saved;
    }
    format!(
        "{saved} ({})",
        crate::i18n::gettext(locale, "not connected")
    )
}

/// The picker's first entry: the system default for sound, the first camera
/// for video, since a camera has no system default.
pub fn default_device_label(locale: Locale, kind: DeviceKind) -> String {
    match kind {
        DeviceKind::Camera => crate::i18n::gettext(locale, "First camera").into_owned(),
        DeviceKind::Microphone | DeviceKind::Speaker => {
            crate::i18n::gettext(locale, "System default").into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picked device that is not plugged in shows the name saved for it,
    /// or its id when it was picked before names were saved; one that is
    /// listed shows its name now, and before the list arrives nothing is
    /// called unplugged.
    #[test]
    fn an_unplugged_device_is_shown_by_its_saved_name() {
        let locale = Locale::English;
        let listed = vec![("0".to_owned(), "Integrated Camera".to_owned())];
        let mut devices = crate::settings::DevicePreferences {
            camera: Some("usb-webcam".into()),
            camera_name: Some("USB Webcam".into()),
            ..Default::default()
        };
        assert_eq!(
            device_label(locale, &devices, DeviceKind::Camera, &listed),
            "USB Webcam (not connected)"
        );
        assert_eq!(
            device_label(locale, &devices, DeviceKind::Camera, &[]),
            "USB Webcam"
        );
        devices.camera_name = None;
        assert_eq!(
            device_label(locale, &devices, DeviceKind::Camera, &listed),
            "usb-webcam (not connected)"
        );
        devices.camera = Some("0".into());
        assert_eq!(
            device_label(locale, &devices, DeviceKind::Camera, &listed),
            "Integrated Camera"
        );
    }

    /// What the theme setting says of a status is found in English too. It is
    /// asked for through `translated`, as the rows are: text asked for
    /// through `gettext` keeps no English words for the search.
    #[test]
    fn a_theme_status_is_found_in_english_too() {
        const SOURCE: &str = include_str!("settings.rs");
        // A checkout may hold the file's lines ended with CRLF.
        let source = SOURCE.replace("\r\n", "\n");
        let said = source
            .split("fn theme_status(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("the function that says them");
        assert!(
            !said.contains("gettext("),
            "asked for through gettext, a status loses its English words: {said}"
        );
        let text = theme_status(Locale::German, crate::theme::palettes::Status::Loading);
        assert_eq!(text.source, "Loading local themes…");
        assert_eq!(
            text.shown,
            crate::i18n::gettext(Locale::German, "Loading local themes…")
        );
    }

    /// With several accounts linked the Theme row says each keeps its own
    /// theme, after the themes' status or the Omarchy line rather than in
    /// their place, and in English too for the search.
    #[test]
    fn the_theme_row_says_each_account_keeps_its_own_theme() {
        use crate::theme::palettes::Status;
        let note = "Each account keeps its own theme.";
        let loading = "Loading local themes…";
        let omarchy = "Follow system uses your Omarchy colours.";
        let german =
            |source: &'static str| crate::i18n::gettext(Locale::German, source).into_owned();

        let one = theme_detail(Locale::German, None, false, 1);
        assert!(one.shown.is_empty() && one.source.is_empty());
        let one = theme_detail(Locale::German, Some(Status::Loading), false, 1);
        assert_eq!(one.source, loading);

        let two = theme_detail(Locale::German, None, false, 2);
        assert_eq!(two.source, note);
        assert_eq!(two.shown, german(note));

        let two = theme_detail(Locale::German, Some(Status::Loading), false, 2);
        assert_eq!(two.source, format!("{loading} {note}"));
        assert_eq!(two.shown, format!("{} {}", german(loading), german(note)));

        let two = theme_detail(Locale::German, None, true, 2);
        assert_eq!(two.source, format!("{omarchy} {note}"));
        assert_eq!(two.shown, format!("{} {}", german(omarchy), german(note)));
    }
}
