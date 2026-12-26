//! Shared keyboard action rules and help strings.
use crate::app::App;
use crate::model::{Action, Page};

/// Ctrl+F searches the open chat, as in WhatsApp, the chat list when no
/// chat is open, and the settings on the Settings page.
pub fn find_action(app: &App) -> Action {
    match app.page {
        Page::Settings => Action::FocusSettingsSearch,
        Page::Chats | Page::Calls | Page::Communities if app.open_chat.is_some() => {
            Action::OpenChatSearch
        }
        _ => Action::FocusSearch,
    }
}

/// Ctrl+E archives the open chat, or unarchives an archived one, as in
/// WhatsApp. Archiving closes the chat, as the chat menus do.
pub fn archive_action(app: &App) -> Option<Action> {
    if !app.chat_view()
        || app.dialog.is_some()
        || app.show_update
        || app.picker.is_some()
        || app.reaction_target.is_some()
        || app.recording.is_some()
    {
        return None;
    }
    let chat = app.chat(app.open_chat.as_deref()?)?;
    Some(Action::SetArchived(chat.id.clone(), !chat.archived))
}

/// Ctrl+Shift+A shows the next linked number, in the switcher's order and
/// wrapping after the last. An account still being added is left through
/// its own Cancel, not by this shortcut.
pub fn next_account_action(app: &App) -> Option<Action> {
    if !app.has_several_accounts()
        || app.adding_account
        || app.dialog.is_some()
        || app.show_update
        || app.picker.is_some()
        || app.reaction_target.is_some()
        || app.recording.is_some()
    {
        return None;
    }
    let next = (app.active + 1) % app.accounts.len();
    Some(Action::SwitchAccount(app.accounts[next].id.clone()))
}

/// The message list's shortcut: Alt+2, but Control+2 on macOS, where
/// Command with a digit opens a chat. `label` shows "Control" as ⌃ there.
const MESSAGES_KEYS: &str = if cfg!(target_os = "macos") {
    "Control+2"
} else {
    "Alt+2"
};

/// Opens the emoji picker from the message input. Control on every platform:
/// `label` would show "Ctrl" as ⌘ on macOS.
const EMOJI_KEYS: &str = if cfg!(target_os = "macos") {
    "Control+. / Control+;"
} else {
    "Ctrl+. / Ctrl+;"
};

/// Deletes the current message for me. A Mac's Delete key is Backspace, and
/// Fn+Delete is Delete.
const DELETE_KEYS: &str = if cfg!(target_os = "macos") {
    "Delete / Fn+Delete"
} else {
    "Delete"
};

/// Deletes the current message for everyone, the same keys with Shift.
const DELETE_FOR_EVERYONE_KEYS: &str = if cfg!(target_os = "macos") {
    "Shift+Delete / Shift+Fn+Delete"
} else {
    "Shift+Delete"
};

/// Shortcuts shown in the help dialog.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+K / Ctrl+Shift+F", "Search chats"),
    ("Ctrl+F", "Search the open chat or the settings"),
    (
        "↑ / ↓, Enter",
        "Walk the open chat's search results and jump to one",
    ),
    ("Ctrl+L", "Focus the message input"),
    (EMOJI_KEYS, "Emoji picker (in the message input)"),
    ("Alt+↑ / Alt+↓", "Previous / next chat"),
    ("Ctrl+Shift+[ / ]", "Previous / next chat, as in WhatsApp"),
    ("Ctrl+1..9", "Open a chat by its position in the chat list"),
    ("Ctrl+Shift+1", "Chats"),
    ("Ctrl+Shift+2", "Calls"),
    ("Ctrl+Shift+3", "Updates"),
    ("Ctrl+Shift+4", "Communities"),
    ("↑", "Edit the previous message (when the input is empty)"),
    ("Enter", "Send (Shift+Enter for a new line)"),
    (
        "Escape",
        "Dismiss the current action, close the chat, or return from search, Calls, Starred or Archived",
    ),
    ("Ctrl+N", "New chat or message yourself"),
    ("Ctrl+E", "Archive or unarchive the open chat"),
    ("Ctrl+Shift+A", "Switch to the next linked number"),
    (
        "Ctrl+V",
        "Paste text, or stage a picture from the clipboard",
    ),
    ("Ctrl+C", "Copy the selected messages"),
    ("Ctrl+B", "Collapse or expand the chat list"),
    (
        "Ctrl+End",
        "Jump to the newest message (when the input is empty)",
    ),
    (MESSAGES_KEYS, "Go to the message list"),
    (
        "↑ / ↓, Home / End, PgUp / PgDn",
        "Move through messages (in the message list)",
    ),
    ("Shift+F10", "Message menu (in the message list)"),
    ("R", "Reply to the message (in the message list)"),
    ("E", "React to the message (in the message list)"),
    ("C", "Copy the message (in the message list)"),
    ("F", "Forward the message (in the message list)"),
    (
        DELETE_KEYS,
        "Delete the message for me (in the message list)",
    ),
    (
        DELETE_FOR_EVERYONE_KEYS,
        "Delete the message for everyone (in the message list)",
    ),
    ("G", "Go to the replied message (in the message list)"),
    ("PgUp / PgDn", "Scroll the open chat by a page"),
    (
        "Home / End",
        "Top / bottom of the open chat (when the input is empty)",
    ),
    ("Ctrl+,", "Settings"),
    ("Ctrl++ / Ctrl+-", "Zoom in / out"),
    ("Ctrl+0", "Reset zoom"),
    ("← / →", "Previous / next item in the media viewer"),
    ("? / Ctrl+/", "Keyboard shortcuts (? when not typing)"),
    ("Ctrl+Shift+L", "Lock CosmicZap (with an app lock password)"),
    ("Ctrl+W", "Close the window (CosmicZap remains in the tray)"),
    ("Ctrl+Q", "Quit"),
];

/// What a shortcut does, in the reader's language. The table keeps each
/// description's English words, which never change under it; this is where
/// each is said.
pub fn does(locale: crate::i18n::Locale, what: &'static str) -> std::borrow::Cow<'static, str> {
    use crate::i18n::gettext;
    match what {
        "Search chats" => gettext(locale, "Search chats"),
        "Search the open chat or the settings" => {
            gettext(locale, "Search the open chat or the settings")
        }
        "Walk the open chat's search results and jump to one" => gettext(
            locale,
            "Walk the open chat's search results and jump to one",
        ),
        "Focus the message input" => gettext(locale, "Focus the message input"),
        "Emoji picker (in the message input)" => {
            gettext(locale, "Emoji picker (in the message input)")
        }
        "Previous / next chat" => gettext(locale, "Previous / next chat"),
        "Previous / next chat, as in WhatsApp" => {
            gettext(locale, "Previous / next chat, as in WhatsApp")
        }
        "Open a chat by its position in the chat list" => {
            gettext(locale, "Open a chat by its position in the chat list")
        }
        "Chats" => gettext(locale, "Chats"),
        "Calls" => gettext(locale, "Calls"),
        "Updates" => gettext(locale, "Updates"),
        "Communities" => gettext(locale, "Communities"),
        "Edit the previous message (when the input is empty)" => gettext(
            locale,
            "Edit the previous message (when the input is empty)",
        ),
        "Send (Shift+Enter for a new line)" => gettext(locale, "Send (Shift+Enter for a new line)"),
        "Dismiss the current action, close the chat, or return from search, Calls, Starred or Archived" => {
            gettext(
                locale,
                "Dismiss the current action, close the chat, or return from search, Calls, Starred or Archived",
            )
        }
        "New chat or message yourself" => gettext(locale, "New chat or message yourself"),
        "Archive or unarchive the open chat" => {
            gettext(locale, "Archive or unarchive the open chat")
        }
        "Switch to the next linked number" => gettext(locale, "Switch to the next linked number"),
        "Paste text, or stage a picture from the clipboard" => {
            gettext(locale, "Paste text, or stage a picture from the clipboard")
        }
        "Copy the selected messages" => gettext(locale, "Copy the selected messages"),
        "Collapse or expand the chat list" => gettext(locale, "Collapse or expand the chat list"),
        "Jump to the newest message (when the input is empty)" => gettext(
            locale,
            "Jump to the newest message (when the input is empty)",
        ),
        "Go to the message list" => gettext(locale, "Go to the message list"),
        "Move through messages (in the message list)" => {
            gettext(locale, "Move through messages (in the message list)")
        }
        "Message menu (in the message list)" => {
            gettext(locale, "Message menu (in the message list)")
        }
        "Reply to the message (in the message list)" => {
            gettext(locale, "Reply to the message (in the message list)")
        }
        "React to the message (in the message list)" => {
            gettext(locale, "React to the message (in the message list)")
        }
        "Copy the message (in the message list)" => {
            gettext(locale, "Copy the message (in the message list)")
        }
        "Forward the message (in the message list)" => {
            gettext(locale, "Forward the message (in the message list)")
        }
        "Delete the message for me (in the message list)" => {
            gettext(locale, "Delete the message for me (in the message list)")
        }
        "Delete the message for everyone (in the message list)" => gettext(
            locale,
            "Delete the message for everyone (in the message list)",
        ),
        "Go to the replied message (in the message list)" => {
            gettext(locale, "Go to the replied message (in the message list)")
        }
        "Scroll the open chat by a page" => gettext(locale, "Scroll the open chat by a page"),
        "Top / bottom of the open chat (when the input is empty)" => gettext(
            locale,
            "Top / bottom of the open chat (when the input is empty)",
        ),
        "Settings" => gettext(locale, "Settings"),
        "Zoom in / out" => gettext(locale, "Zoom in / out"),
        "Reset zoom" => gettext(locale, "Reset zoom"),
        "Previous / next item in the media viewer" => {
            gettext(locale, "Previous / next item in the media viewer")
        }
        "Keyboard shortcuts (? when not typing)" => {
            gettext(locale, "Keyboard shortcuts (? when not typing)")
        }
        "Lock CosmicZap (with an app lock password)" => {
            gettext(locale, "Lock CosmicZap (with an app lock password)")
        }
        "Close the window (CosmicZap remains in the tray)" => {
            gettext(locale, "Close the window (CosmicZap remains in the tray)")
        }
        "Quit" => gettext(locale, "Quit"),
        other => other.into(),
    }
}

/// Uses Command and Option labels on macOS.
pub fn label(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.replace("Control", "⌃")
            .replace("Ctrl", "⌘")
            .replace("Strg", "⌘")
            .replace("Alt", "⌥")
    } else {
        keys.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every description the shortcuts dialog shows is asked for by its own
    /// literal, so a catalog can translate it, and a language without the
    /// words keeps the English.
    #[test]
    fn every_shortcut_description_is_said_through_gettext() {
        let source = include_str!("keys.rs");
        // The function's own text, however rustfmt lays it out.
        let said = source
            .split("pub fn does(")
            .nth(1)
            .and_then(|rest| {
                rest.split(
                    "
}
",
                )
                .next()
            })
            .expect("the function that says them");
        let english = crate::i18n::Locale::default();
        for (_, what) in SHORTCUTS {
            assert!(
                said.contains(&format!("\"{what}\"")),
                "{what:?} is not said by its own literal"
            );
            assert_eq!(does(english, what), *what);
        }
    }

    #[test]
    fn ctrl_f_searches_the_open_chat_the_list_or_the_settings() {
        let root = tempfile::tempdir().unwrap();
        let mut app = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        )
        .0;
        assert!(matches!(find_action(&app), Action::FocusSearch));
        app.open_chat = Some("1@s.whatsapp.net".into());
        app.page = Page::Chats;
        assert!(matches!(find_action(&app), Action::OpenChatSearch));
        app.page = Page::Settings;
        assert!(matches!(find_action(&app), Action::FocusSettingsSearch));
        app.page = Page::Wallpaper;
        assert!(matches!(find_action(&app), Action::FocusSearch));
    }
}
