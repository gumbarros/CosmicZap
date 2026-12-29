//! The navigation rail: the pages, the chat lists, settings and accounts.

use cosmic::iced::{Alignment, Length};
use cosmic::{theme, widget};

use super::{accounts, chats};
use crate::look;
use crate::model::{Element, Message, Model};
use cosmiczap_core::model::{Action, Page, SidebarDisplayMode};
use cosmiczap_core::ui::rail::Destination;

/// The column every icon and avatar is centred in, under the header's own
/// sidebar button.
pub(super) const WIDTH: f32 = 56.0;
/// The space beside the icon column balances the window inset and fits the
/// compact chat list's scrollbar.
pub(super) const RAIL_WIDTH: f32 = WIDTH + 8.0;

/// Centres `face` in the icon column, whatever the rail's width.
pub(super) fn centred<'a>(face: impl Into<Element<'a>>) -> Element<'a> {
    widget::container(face)
        .center_x(Length::Fixed(WIDTH))
        .into()
}

pub fn view(model: &Model) -> Element<'_> {
    let app = &model.app;
    let button = |destination: &Destination| centred(button(model, *destination));
    let top = [
        Destination::Chats,
        Destination::Calls,
        Destination::Updates,
        Destination::Communities,
    ];
    let bottom = [
        Destination::AllUnread,
        Destination::Starred,
        Destination::Archived,
        Destination::Locked,
        Destination::Settings,
    ];
    let mut column = widget::column::with_capacity(12)
        .extend(top.iter().map(button))
        .spacing(4)
        .width(Length::Fill);
    let compact = app.sidebar_mode() == SidebarDisplayMode::CollapsedIconsOnly
        && matches!(app.page, Page::Chats | Page::Settings | Page::Wallpaper)
        && !model.narrow();
    column = if compact {
        column
            .push(
                widget::container(widget::divider::horizontal::light())
                    .padding([0, 8])
                    .width(Length::Fixed(WIDTH)),
            )
            .push(chats::compact(model))
    } else {
        column.push(widget::space::vertical())
    };
    column = column
        .extend(
            bottom
                .iter()
                .filter(|destination| destination.offered(app))
                .map(button),
        )
        .push(centred(accounts::button(model)));
    widget::container(column)
        .width(Length::Fixed(RAIL_WIDTH))
        .height(Length::Fill)
        .padding([8, 0])
        .into()
}

fn face(model: &Model, destination: Destination) -> (&'static str, String, u32) {
    let app = &model.app;
    let named = |name: String, keys: &str| format!("{name} ({keys})");
    match destination {
        Destination::Chats => ("chat-symbolic", named(model.tr("Chats"), "Ctrl+Shift+1"), 0),
        Destination::Calls => (
            "call-start-symbolic",
            named(model.tr("Calls"), "Ctrl+Shift+2"),
            0,
        ),
        Destination::Updates => (
            "view-paged-symbolic",
            named(model.tr("Updates"), "Ctrl+Shift+3"),
            0,
        ),
        Destination::Communities => (
            "system-users-symbolic",
            named(model.tr("Communities"), "Ctrl+Shift+4"),
            app.communities
                .iter()
                .map(|community| app.community_unread(community))
                .sum::<usize>() as u32,
        ),
        Destination::AllUnread => (
            "mail-unread-symbolic",
            model.tr("Unread in every account"),
            app.unread_chat_count_everywhere(),
        ),
        Destination::Starred => ("starred-symbolic", model.tr("Starred messages"), 0),
        Destination::Archived => (
            "folder-symbolic",
            model.tr("Archived"),
            app.archived_unread() as u32,
        ),
        Destination::Locked => ("changes-prevent-symbolic", model.tr("Locked"), 0),
        Destination::Settings if destination.lit(app) => (
            "emblem-system-symbolic",
            model.tr("Close settings (Ctrl+,)"),
            0,
        ),
        Destination::Settings => ("emblem-system-symbolic", model.tr("Settings (Ctrl+,)"), 0),
    }
}

fn app_has_unread(model: &Model) -> bool {
    model.app.chats_to_mark_read().next().is_some()
}

fn button(model: &Model, destination: Destination) -> Element<'_> {
    let (icon, label, count) = face(model, destination);
    let spoken = if count > 0 {
        format!("{label}, {count}")
    } else {
        label.clone()
    };
    let press = destination
        .actions(&model.app)
        .into_iter()
        .map(Message::Do)
        .collect();
    let button = widget::button::icon(look::named(icon))
        .selected(destination.lit(&model.app))
        .class(theme::Button::Icon)
        .on_press(Message::Batch(press))
        .name(spoken);
    let mut face: Element<'_> = button.into();
    if destination == Destination::Chats {
        let label = model.tr("Mark all as read");
        let icon = "object-select-symbolic";
        let item = if app_has_unread(model) {
            crate::menu::item(label, icon, Action::MarkAllRead)
        } else {
            crate::menu::disabled(label, icon)
        };
        face = crate::menu::context(face, vec![item]);
    }
    if count > 0 {
        face = cosmic::iced::widget::stack(vec![
            face,
            widget::container(look::small_badge(count))
                .width(Length::Fixed(40.0))
                .align_x(Alignment::End)
                .into(),
        ])
        .into();
    }
    widget::tooltip(
        face,
        widget::text::caption(label),
        widget::tooltip::Position::Right,
    )
    .into()
}
