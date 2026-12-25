//! Keyboard shortcuts of the window, the same as ZapFast's. Fields keep what
//! they type: a shortcut that is plain text only counts when no field took
//! the key.

use cosmic::iced::keyboard::{
    Event, Key,
    key::{Code, Named, Physical},
};

use crate::model::{Model, Task};
use cosmiczap_core::app::App;
use cosmiczap_core::model::{Action, Dialog, InfoView, Page, PickerTab};
use cosmiczap_core::ui::{keys as rules, rail::Destination};

pub fn handle(model: &mut Model, event: Event, captured: bool) -> Task {
    let (key, physical, modifiers) = match event {
        Event::ModifiersChanged(modifiers) => {
            model.modifiers = modifiers;
            return Task::none();
        }
        Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        } => (key, physical_key, modifiers),
        _ => return Task::none(),
    };
    model.modifiers = modifiers;
    let command = modifiers.command();
    let (shift, alt) = (modifiers.shift(), modifiers.alt());
    let text = match key.as_ref() {
        Key::Character(text) => text.to_lowercase(),
        _ => String::new(),
    };
    // Works everywhere, the lock included. AltGr+Q types a character.
    if command && !alt && !shift && text == "q" {
        model.app.actions.push(Action::Quit);
        return Task::none();
    }
    if model.app.app_lock.is_locked() {
        return Task::none();
    }
    let escape = key == Key::Named(Named::Escape);
    if escape && !model.open.is_empty() {
        model.open.clear();
        return Task::none();
    }
    if let Some(task) = crate::views::key(model, &key, modifiers, captured) {
        return task;
    }
    let app = &mut model.app;
    if escape {
        if modifiers.is_empty() {
            let action = left_by_escape(app, model.size.width);
            app.actions.extend(action);
        }
        return Task::none();
    }
    // These cover the window and take every other key.
    if app.camera.is_some()
        || app.picture_edit.is_some()
        || app.image_preview.is_some()
        || app.sticker_view.is_some()
    {
        return Task::none();
    }
    if alt && !command && !shift {
        match key.as_ref() {
            Key::Named(Named::ArrowUp) => step(app, -1),
            Key::Named(Named::ArrowDown) => step(app, 1),
            _ => {}
        }
        return Task::none();
    }
    if !command && !alt && text == "?" && !captured {
        app.actions.push(Action::ShowDialog(Dialog::Shortcuts));
        return Task::none();
    }
    if !command || alt {
        return Task::none();
    }
    // By the digit's place on the keyboard: with Shift held, layouts report
    // the digits as their symbols.
    if shift && let Some(destination) = destination(&physical) {
        if app.is_linked() {
            let actions = destination.actions(app);
            app.actions.extend(actions);
        }
        return Task::none();
    }
    let action = match (text.as_str(), shift) {
        ("w", false) => Some(Action::CloseWindow),
        ("k", false) | ("f", true) => Some(Action::FocusSearch),
        ("f", false) => Some(rules::find_action(app)),
        ("l", true) => app
            .settings
            .app_lock_hash
            .is_some()
            .then_some(Action::LockApp),
        ("l", false) => (app.chat_view() && app.open_chat.is_some() && clear(app))
            .then_some(Action::FocusComposer),
        ("n", false) => app
            .is_linked()
            .then_some(Action::ShowDialog(Dialog::NewChat)),
        ("e", false) => rules::archive_action(app),
        ("b", false) => Some(Action::ToggleSidebar),
        (",", _) => Some(Action::ToggleSettings),
        ("a", true) => rules::next_account_action(app),
        ("." | ";", false) => crate::views::composer::takes_emoji(app)
            .then_some(Action::TogglePicker(PickerTab::Emoji)),
        ("{" | "[", true) => {
            step(app, -1);
            None
        }
        ("}" | "]", true) => {
            step(app, 1);
            None
        }
        ("+" | "=", _) => Some(Action::ZoomBy(0.1)),
        ("-", _) => Some(Action::ZoomBy(-0.1)),
        ("0", _) => Some(Action::ResetZoom),
        ("/", _) => Some(Action::ShowDialog(Dialog::Shortcuts)),
        (digit, false) if digit.len() == 1 && ("1"..="9").contains(&digit) => {
            if app.page == Page::Chats && clear(app) {
                pick(app, usize::from(digit.as_bytes()[0] - b'1'), true);
            }
            None
        }
        _ => None,
    };
    app.actions.extend(action);
    Task::none()
}

/// Whether nothing that takes the keys covers the chat.
fn clear(app: &App) -> bool {
    app.dialog.is_none()
        && !app.show_update
        && app.picker.is_none()
        && app.reaction_target.is_none()
        && app.recording.is_none()
}

fn destination(key: &Physical) -> Option<Destination> {
    match key {
        Physical::Code(Code::Digit1) => Some(Destination::Chats),
        Physical::Code(Code::Digit2) => Some(Destination::Calls),
        Physical::Code(Code::Digit3) => Some(Destination::Updates),
        Physical::Code(Code::Digit4) => Some(Destination::Communities),
        _ => None,
    }
}

/// Where a step from `current` lands in a list that wraps.
fn wrapped(current: Option<usize>, step: isize, len: usize) -> usize {
    current.map_or(0, |at| {
        (at as isize + step).rem_euclid(len.max(1) as isize) as usize
    })
}

/// Opens the previous or next chat of the list on show, wrapping.
fn step(app: &mut App, step: isize) {
    let at = if every_account(app) {
        let current = app.all_unread.iter().position(|row| row.open);
        wrapped(current, step, app.all_unread.len())
    } else {
        let chats = app.visible_chats();
        let current = app
            .open_chat
            .as_ref()
            .and_then(|open| chats.iter().position(|chat| chat.id == *open));
        wrapped(current, step, chats.len())
    };
    pick(app, at, false);
}

fn every_account(app: &App) -> bool {
    app.show_all_unread && app.page == Page::Chats
}

/// Opens the chat at a place of the list on show.
fn pick(app: &mut App, at: usize, by_number: bool) {
    if every_account(app) {
        let action = app.all_unread.get(at).map(|row| Action::OpenUnreadIn {
            account: row.account.clone(),
            chat: row.chat.clone(),
        });
        app.actions.extend(action);
        return;
    }
    let Some(next) = app.visible_chats().get(at).map(|chat| chat.id.clone()) else {
        return;
    };
    if by_number {
        app.search_selected = None;
    }
    // The Unread filter keeps the chat in place once it is read.
    if app.search.trim().is_empty() && !app.show_archived {
        app.actions.push(Action::KeepUnread(next.clone()));
    }
    app.scroll_chat_into_view = Some(next.clone());
    app.actions.push(Action::OpenChat(next));
}

/// The topmost thing that Escape leaves, one per press.
fn left_by_escape(app: &App, width: f32) -> Option<Action> {
    let search = app.chat_search_visible();
    let recording = app.recording.is_some() && app.chat_view() && app.open_chat.is_some();
    Some(if app.picture_edit.is_some() {
        Action::CancelPictureEdit
    } else if app.image_preview.is_some() {
        Action::CloseImagePreview
    } else if app.sticker_view.is_some() {
        Action::CloseStickerPreview
    } else if app.show_update {
        Action::CloseUpdate
    } else if matches!(app.dialog, Some(Dialog::SendContact(_)))
        && app.send_contact_picked.is_some()
    {
        Action::BackToContacts
    } else if app.dialog.is_some() {
        Action::CloseDialog
    } else if recording {
        Action::CancelRecording
    } else if app.picker.is_some() || app.reaction_target.is_some() {
        Action::ClosePicker
    } else if app.selection.is_some() {
        Action::CancelSelection
    } else if every_account(app) {
        Action::ShowAllUnread(false)
    } else if app.show_starred {
        Action::ToggleStarred
    } else if app.emoji_suggestions_open() {
        Action::CloseEmojiSuggestions
    } else if app.mention_start.is_some() {
        Action::CloseMentions
    } else if !app.pending.is_empty() {
        Action::ClearPending
    } else if app.editing.is_some() {
        Action::CancelEdit
    } else if app.reply_to.is_some() {
        Action::CancelReply
    } else if search {
        Action::CloseChatSearch
    } else if app.call_fullscreen {
        // The window shrinks first, and only the next press puts the call
        // aside. Neither ends it.
        Action::ToggleCallFullscreen
    } else if app.call_surface_open() {
        Action::LeaveCallSurface
    } else if app.info_visible() && app.group_name_edit.is_some() {
        Action::CloseGroupName
    } else if app.info_visible() && app.group_description_edit.is_some() {
        Action::CloseGroupDescription
    } else if app.info_visible() && app.contact_edit.is_some() {
        Action::CloseContactEdit
    } else if app.info_visible() {
        match app.info.as_ref().map(|info| info.view) {
            Some(InfoView::Overview) | None => Action::CloseInfo,
            Some(_) => Action::ShowInfo(InfoView::Overview),
        }
    } else if app.page == Page::Wallpaper {
        Action::Open(Page::Settings)
    } else if app.page == Page::Settings && !app.settings_search.is_empty() {
        Action::SearchSettings(String::new())
    } else if app.page == Page::Calls && app.new_call {
        Action::ShowNewCall(false)
    } else if app.page == Page::Updates && app.status_composing {
        Action::ComposeStatus
    } else if app.page == Page::Updates && app.status_viewer.is_some() {
        Action::CloseStatusViewer
    } else if (app.page == Page::Calls && width < crate::NARROW && app.call_picked())
        || (app.page == Page::Communities && app.open_chat.is_some())
    {
        Action::CloseChat
    } else if app.page == Page::Communities && app.selected_community.is_some() {
        Action::SelectCommunity(None)
    } else if app.page != Page::Chats {
        Action::Open(Page::Chats)
    } else if !app.search.is_empty() {
        Action::Search(String::new())
    } else if app.open_chat.is_some() {
        Action::CloseChat
    } else if app.locked_folder {
        Action::CloseLockedFolder
    } else if app.show_archived {
        Action::ShowArchived(false)
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_wrap_at_both_ends_and_start_at_the_first() {
        assert_eq!(wrapped(None, -1, 4), 0);
        assert_eq!(wrapped(Some(0), -1, 4), 3);
        assert_eq!(wrapped(Some(3), 1, 4), 0);
        assert_eq!(wrapped(Some(1), 1, 4), 2);
        assert_eq!(wrapped(None, 1, 0), 0);
    }

    #[test]
    fn destinations_go_by_place_on_the_keyboard() {
        assert!(matches!(
            destination(&Physical::Code(Code::Digit4)),
            Some(Destination::Communities)
        ));
        assert!(destination(&Physical::Code(Code::Digit5)).is_none());
    }
}
