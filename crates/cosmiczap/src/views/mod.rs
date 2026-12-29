//! What the window shows, and where.

pub mod accounts;
mod announcements;
pub mod call;
pub mod calls;
pub mod camera;
pub mod chats;
pub mod communities;
pub mod composer;
pub mod conversation;
pub mod dialogs;
pub mod info;
pub mod lock;
pub mod login;
pub mod message;
pub mod picker;
pub mod picture_editor;
pub mod rail;
pub mod search;
pub mod settings;
pub mod update;
pub mod updates;
pub mod viewer;

use cosmic::Apply;
use cosmic::iced::keyboard::{Key, Modifiers};
use cosmic::iced::{Alignment, Length};
use cosmic::widget;

use crate::look;
use crate::model::{Element, Message, Model, Task};
use cosmiczap_core::backend::LinkStatus;
use cosmiczap_core::model::{Action, Page, ToastKind};

pub fn header_start(model: &Model) -> Vec<Element<'_>> {
    if model.app.app_lock.is_locked() || !model.app.is_linked() {
        return Vec::new();
    }
    if model.narrow() && !list_only(model) {
        return vec![look::icon_button(
            "go-previous-symbolic",
            model.tr("Back"),
            Some(Message::Do(back(model))),
        )];
    }
    vec![
        widget::container(look::icon_button(
            "navbar-open-symbolic",
            model.tr("Toggle sidebar"),
            Some(Message::Do(Action::ToggleSidebar)),
        ))
        .center_x(Length::Fixed(rail::WIDTH))
        .into(),
    ]
}

fn back(model: &Model) -> Action {
    match model.app.page {
        Page::Settings => Action::ToggleSettings,
        Page::Wallpaper => Action::NavigateBack,
        Page::Updates if model.app.status_viewer.is_some() => Action::CloseStatusViewer,
        Page::Updates => Action::ComposeStatus,
        Page::Communities if model.app.current_chat().is_none() => Action::SelectCommunity(None),
        _ => Action::CloseChat,
    }
}

pub fn header_center(_model: &Model) -> Vec<Element<'_>> {
    Vec::new()
}

pub fn header_end(_model: &Model) -> Vec<Element<'_>> {
    Vec::new()
}

/// Whether a narrow window shows the list rather than what was opened from it.
pub fn list_only(model: &Model) -> bool {
    let app = &model.app;
    match app.page {
        Page::Chats => app.current_chat().is_none(),
        Page::Calls => app.current_chat().is_none() || !app.call_picked(),
        Page::Updates => app.status_viewer.is_none() && !app.status_composing,
        Page::Communities => app.current_chat().is_none() && app.selected_community.is_none(),
        Page::Settings | Page::Wallpaper => false,
    }
}

/// The modal dialog, if one is open.
pub fn dialog(model: &Model) -> Option<Element<'_>> {
    if model.app.app_lock.is_locked() {
        return None;
    }
    update::dialog(model).or_else(|| dialogs::view(model))
}

pub fn view(model: &Model) -> Element<'_> {
    widget::column::with_children([
        announcements::view(model.app.announcer.regions()),
        content(model),
    ])
    .into()
}

fn content(model: &Model) -> Element<'_> {
    let app = &model.app;
    // Locked, nothing else is drawn: no list, no messages, no toasts.
    if app.app_lock.is_locked() {
        return lock::view(model);
    }
    if !app.is_linked() {
        return with_toasts(model, login::view(model));
    }
    // What covers the whole window, topmost first.
    if let Some(over) = camera::view(model)
        .or_else(|| picture_editor::view(model))
        .or_else(|| viewer::view(model))
        .or_else(|| call::surface(model))
    {
        return with_toasts(model, over);
    }
    let mut column = widget::column::with_capacity(4);
    column = column.push_maybe(banner(model));
    column = column.push(body(model));
    column = column.push_maybe(call::strip(model));
    let mut view: Element<'_> = column.into();
    if let Some(picker) = picker::reaction(model) {
        view = widget::popover(view).popup(picker).into();
    }
    if app.dropping {
        view = widget::popover(view).popup(drop_target(model)).into();
    }
    with_toasts(model, view)
}

fn body(model: &Model) -> Element<'_> {
    let app = &model.app;
    let mut row = widget::row::with_capacity(5).height(Length::Fill);
    let narrow = model.narrow();
    if narrow && !list_only(model) {
        return main(model);
    }
    row = row.push(rail::view(model));
    let full_list = app.sidebar_mode() == cosmiczap_core::model::SidebarDisplayMode::Expanded
        || matches!(app.page, Page::Calls | Page::Updates | Page::Communities);
    if full_list || narrow {
        let list = match app.page {
            Page::Calls => calls::list(model),
            Page::Updates => updates::list(model),
            Page::Communities => communities::list(model),
            _ => chats::view(model),
        };
        let width = if narrow {
            Length::Fill
        } else {
            Length::Fixed(app.settings.sidebar_width.clamp(240.0, 480.0))
        };
        row = row
            .push(look::edge())
            .push(widget::container(list).width(width).height(Length::Fill));
    }
    if !narrow {
        row = row.push(look::edge());
        row = row.push(main(model));
    }
    row.into()
}

/// Whether the rail stands in for the chat list, with pictures only.
pub fn rail_mode(model: &Model) -> bool {
    model.app.sidebar_mode() == cosmiczap_core::model::SidebarDisplayMode::CollapsedIconsOnly
        && !model.narrow()
}

/// The page or the open chat, with the panes beside it.
fn main(model: &Model) -> Element<'_> {
    let app = &model.app;
    let chat_open = app.current_chat().is_some();
    let page = match app.page {
        Page::Settings => settings::view(model),
        Page::Wallpaper => settings::wallpaper(model),
        Page::Chats => conversation::view(model),
        Page::Calls if chat_open => conversation::view(model),
        Page::Communities if chat_open => conversation::view(model),
        Page::Calls => calls::view(model),
        Page::Updates => updates::view(model),
        Page::Communities => communities::view(model),
    };
    let side = if !chat_open || matches!(app.page, Page::Settings | Page::Wallpaper) {
        None
    } else if app.info_visible() {
        Some(info::view(model))
    } else if app.chat_search_visible() {
        Some(search::view(model))
    } else {
        None
    };
    let Some(side) = side else {
        return page;
    };
    // Too narrow for both: the pane covers the chat.
    if model.size.width < 1020.0 {
        return side;
    }
    widget::row::with_children(vec![
        widget::container(page).width(Length::Fill).into(),
        look::edge(),
        widget::container(side).width(Length::Fixed(340.0)).into(),
    ])
    .height(Length::Fill)
    .into()
}

/// The connection and history line above everything, when there is news.
fn banner(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    let retry = || Some((model.tr("Retry"), Message::Do(Action::Reconnect)));
    let (icon, text, button) = match &app.link {
        LinkStatus::Connected if app.syncing => (
            "emblem-synchronizing-symbolic",
            match app.sync_percent {
                Some(percent) => model
                    .tr("Loading chat history… {percent}%")
                    .replace("{percent}", &percent.to_string()),
                None => model.tr("Loading chat history…"),
            },
            None,
        ),
        LinkStatus::Connected => {
            let update = app.update.as_ref()?;
            (
                "software-update-available-symbolic",
                model
                    .tr("CosmicZap {version} is available")
                    .replace("{version}", &update.version),
                Some((model.tr("Update"), Message::Do(Action::ShowUpdate))),
            )
        }
        LinkStatus::Starting | LinkStatus::Connecting => (
            "emblem-synchronizing-symbolic",
            model.tr("Connecting to WhatsApp…"),
            None,
        ),
        LinkStatus::Disconnected { reason } => (
            "network-offline-symbolic",
            model
                .tr("Offline ({reason}). Reconnecting…")
                .replace("{reason}", reason),
            retry(),
        ),
        LinkStatus::Failed(message) => ("dialog-error-symbolic", message.clone(), retry()),
        LinkStatus::Unlinked { .. } | LinkStatus::LoggedOut => {
            ("phone-symbolic", model.tr("Not linked to a phone"), None)
        }
    };
    Some(
        widget::row::with_capacity(3)
            .push(look::symbol(icon, 16))
            .push(widget::text::body(text).width(Length::Fill))
            .push_maybe(
                button.map(|(label, press)| widget::button::standard(label).on_press(press)),
            )
            .spacing(10)
            .align_y(Alignment::Center)
            .apply(widget::container)
            .padding([6, 14])
            .width(Length::Fill)
            .class(cosmic::theme::Container::Card)
            .into(),
    )
}

fn drop_target(model: &Model) -> Element<'_> {
    let name = model
        .app
        .current_chat()
        .map(|chat| model.app.chat_title(chat))
        .unwrap_or_default();
    widget::column::with_children(vec![
        look::symbol("mail-attachment-symbolic", 32),
        widget::text::heading(model.tr("Drop to send to {name}").replace("{name}", &name)).into(),
    ])
    .spacing(10)
    .align_x(Alignment::Center)
    .apply(widget::container)
    .padding(28)
    .class(cosmic::theme::Container::Dialog(true))
    .into()
}

fn with_toasts<'a>(model: &'a Model, view: Element<'a>) -> Element<'a> {
    if model.app.toasts.is_empty() {
        return view;
    }
    let toasts = model.app.toasts.iter().enumerate().map(|(at, toast)| {
        widget::row::with_children(vec![
            look::symbol(
                if toast.kind == ToastKind::Error {
                    "dialog-error-symbolic"
                } else {
                    "dialog-information-symbolic"
                },
                16,
            ),
            widget::text::body(toast.message.as_str())
                .width(Length::Fill)
                .into(),
            look::icon_button(
                "window-close-symbolic",
                model.tr("Close"),
                Some(Message::Do(Action::DismissToast(at))),
            ),
        ])
        .spacing(10)
        .align_y(Alignment::Center)
        .apply(widget::container)
        .padding([8, 14])
        .max_width(520.0)
        .class(cosmic::theme::Container::Tooltip)
        .into()
    });
    let toasts = widget::column::with_children(toasts.collect::<Vec<_>>())
        .spacing(8)
        .apply(widget::container)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(20);
    cosmic::iced::widget::stack(vec![view, toasts.into()]).into()
}

/// Keys the topmost view takes before the window's shortcuts. `None` leaves
/// the key to them.
pub fn key(model: &mut Model, key: &Key, modifiers: Modifiers, captured: bool) -> Option<Task> {
    if model.app.camera.is_some() {
        return camera::key(model, key);
    }
    if model.app.picture_edit.is_some() {
        return picture_editor::key(model, key, modifiers);
    }
    if model.app.image_preview.is_some() || model.app.sticker_view.is_some() {
        return viewer::key(model, key, modifiers);
    }
    if model.app.dialog.is_some() {
        return dialogs::key(model, key, modifiers, captured);
    }
    if model.app.page == Page::Updates
        && let Some(task) = updates::key(model, key, captured)
    {
        return Some(task);
    }
    // The search field leaves the arrows, which walk its results.
    if modifiers.is_empty() && chats::key(model, key) {
        return Some(Task::none());
    }
    conversation::key(model, key, modifiers, captured)
}

/// Brings widgets in step with the core after a frame: focus it asked for,
/// text it changed, places it wants in view.
pub fn settle(model: &mut Model) -> Task {
    Task::batch([
        composer::settle(model),
        chats::settle(model),
        conversation::settle(model),
        search::settle(model),
        dialogs::settle(model),
        login::settle(model),
        call::settle(model),
        viewer::settle(model),
        camera::settle(model),
        picture_editor::settle(model),
        picker::settle(model),
        settings::settle(model),
    ])
}

/// The local files of a `text/uri-list`, as a file manager drags or copies
/// them.
pub fn files_of(list: &str) -> Vec<std::path::PathBuf> {
    list.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| url::Url::parse(line.trim()).ok())
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropped_addresses_become_paths() {
        let list = "# copied\r\nfile:///tmp/a%20b.png\r\nhttps://example.org/c.png\r\n";
        assert_eq!(
            super::files_of(list),
            [std::path::PathBuf::from("/tmp/a b.png")]
        );
    }
}
