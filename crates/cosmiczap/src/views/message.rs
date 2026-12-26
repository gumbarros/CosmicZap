//! One message of a conversation: its bubble, what is in it, and its menu.

use crate::model::{Element, Model};
use cosmiczap_core::model::Message;

/// Where a message stands among its neighbours, decided by the conversation.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    /// The first of a run from one sender: it carries the name and avatar.
    pub first: bool,
    /// The last of a run from one sender.
    pub last: bool,
    /// While messages are being selected, whether this one is.
    pub selected: Option<bool>,
    /// The message a jump landed on.
    pub highlighted: bool,
    /// The widest a bubble may be.
    pub width: f32,
}

mod animation;
pub(crate) use animation::Animations;
mod cards;
mod media;
mod menus;
mod rich;

use crate::model::{Message as Event, toggle};
use crate::{look, menu};
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmiczap_core::model::{Action, ChatKind, Content, Delivery, Dialog};
use cosmiczap_core::ui::conversation as legacy;

#[allow(unused_imports)]
pub use rich::text;

/// The conversation uses the same album boundaries as the core.
#[allow(unused_imports)]
pub use legacy::album_run;

fn button<'a>(label: impl Into<String>, action: Option<Action>) -> widget::Button<'a, Event> {
    let label = label.into();
    widget::button::custom(widget::text::body(label.clone()))
        .name(label)
        .on_press_maybe(action.map(Event::Do))
}

fn row<'a>() -> widget::Row<'a, Event, cosmic::Theme, cosmic::Renderer> {
    widget::Row::new()
        .spacing(cosmic::theme::spacing().space_xxs)
        .align_y(Alignment::Center)
}

fn column<'a>() -> widget::Column<'a, Event, cosmic::Theme, cosmic::Renderer> {
    widget::Column::new().spacing(cosmic::theme::spacing().space_xxs)
}

/// The whole row: side, avatar, bubble, reactions and context menu.
pub fn view<'a>(model: &'a Model, message: &'a Message, place: Place) -> Element<'a> {
    if let Content::DisappearingTimer { seconds } = message.content {
        return widget::container(look::hint(cosmiczap_core::util::disappearing_change(
            model.app.locale,
            &sender(model, message),
            seconds,
        )))
        .center_x(Length::Fill)
        .into();
    }
    let width = if place.width > 0.0 {
        place.width
    } else {
        480.0
    };
    let show_sender = !message.from_me
        && model
            .app
            .chat(&message.chat)
            .is_some_and(legacy::shows_sender_pictures);
    let mut inside = column().spacing(6);
    if place.first && show_sender {
        inside = inside.push(
            widget::button::custom(look::accent_text(sender(model, message)))
                .class(cosmic::theme::Button::Transparent)
                .padding(0)
                .on_press(Action::OpenInfo(message.sender.clone()).into()),
        );
    }
    if message.forwarded {
        inside = inside.push(
            row()
                .push(look::symbol("mail-forward-symbolic", 12))
                .push(look::hint(model.tr("Forwarded"))),
        );
    }
    if let Some(quote) = &message.quoted {
        inside = inside.push(quoted(model, quote));
    }
    inside = inside
        .push(cards::body(model, message))
        .push_maybe(cards::footer(model, message))
        .width(Length::Shrink);
    // The clock sits at the end of a bubble no wider than what it holds.
    let bubble = column()
        .spacing(2)
        .push(inside)
        .push(footer(model, message, true))
        .push(strut(model, message))
        .width(Length::Shrink);
    let bubble = widget::container(bubble)
        .width(Length::Shrink)
        .max_width(width)
        .padding([8, 12])
        .class(look::bubble(
            message.from_me,
            place.highlighted || place.selected == Some(true),
        ));
    if let Some(selected) = place.selected
        && cosmiczap_core::app::can_select(&message.content)
    {
        let action = if model.modifiers.shift() {
            Action::SelectRange(message.id.clone())
        } else {
            Action::ToggleSelected(message.id.clone())
        };
        let check = widget::checkbox(selected).on_toggle({
            let action = action.clone();
            move |_| Event::Do(action.clone())
        });
        let bubble: Element<'_> = if matches!(message.content, Content::Audio { .. }) {
            widget::mouse_area(bubble).on_press(action.into()).into()
        } else {
            let hit = widget::mouse_area(widget::space().width(Length::Fill).height(Length::Fill))
                .on_press(action.into());
            cosmic::iced::widget::stack(vec![bubble.into(), hit.into()]).into()
        };
        let side = if message.from_me {
            Alignment::End
        } else {
            Alignment::Start
        };
        let bubble = widget::container(bubble).width(Length::Fill).align_x(side);
        let line = widget::container(row().push(check).push(bubble)).width(Length::Fill);
        return sweeps(widget::mouse_area(line), message, None);
    }
    // The conversation's own menu stays away while the pointer is on a bubble.
    let (enter, leave) = (message.id.clone(), message.id.clone());
    let over = model.value(BUBBLE) == message.id;
    let bubble = widget::mouse_area(bubble)
        .on_enter(crate::model::edit("pointer over bubble", move |model| {
            model.values.insert(BUBBLE, enter.clone());
        }))
        .on_exit(crate::model::edit("leave bubble", move |model| {
            if model.value(BUBBLE) == leave {
                model.values.remove(BUBBLE);
            }
        }));
    let bubble = if model.modifiers.command() && cosmiczap_core::app::can_select(&message.content) {
        bubble.on_press(Action::SelectMessage(message.id.clone()).into())
    } else {
        // A press here never reaches the row, so a sweep begins here as well.
        let bubble = if cosmiczap_core::app::can_select(&message.content) {
            bubble.on_press(press(message))
        } else {
            bubble
        };
        let bubble = bubble.on_release(Action::PointMessage(message.id.clone()).into());
        if legacy::can_reply(&message.content) {
            bubble.on_double_click(Action::Reply(message.id.clone()).into())
        } else {
            bubble
        }
    };
    let name = format!("message-menu:{}:{}", message.chat, message.id);
    let hover =
        model.pointer_inside && model.pointer_in_transcript && model.value("message-hover") == name;
    let more = look::icon_button(
        "view-more-symbolic",
        model.tr("More options"),
        toggle(&name),
    );
    let more = menu::button(model, &name, more, || {
        menus::items(model, message, Some(&name))
    });
    let can_reply = model
        .app
        .chat(&message.chat)
        .is_some_and(|chat| chat.can_send())
        && !matches!(
            message.content,
            Content::Revoked | Content::PhoneOnly { .. } | Content::Call { .. }
        );
    // The room of the buttons is kept while they are away, so nothing moves
    // as the pointer passes over the messages.
    let shown = hover || model.is_open(&name);
    let mut buttons = Vec::with_capacity(3);
    if shown {
        if menus::can_react(model, message) {
            buttons.push(look::icon_button(
                "face-smile-symbolic",
                model.tr("React"),
                Event::Do(legacy::open_reaction_picker_action(
                    &message.chat,
                    &message.id,
                    false,
                )),
            ));
        }
        if can_reply {
            buttons.push(look::icon_button(
                "mail-reply-sender-symbolic",
                model.tr("Reply"),
                Event::Do(Action::Reply(message.id.clone())),
            ));
        }
        buttons.push(more);
        if message.from_me {
            buttons.reverse();
        }
    }
    let controls = widget::container(widget::row::with_children(buttons))
        .width(CONTROLS)
        .align_x(if message.from_me {
            Alignment::End
        } else {
            Alignment::Start
        });
    let mut content = column()
        .spacing(2)
        .push(menu::context_when(bubble, over, || {
            menus::items(model, message, None)
        }));
    content = content
        .push_maybe(menus::reactions(model, message))
        .width(Length::Shrink);
    let mut line = row();
    if message.from_me {
        line = line.push(controls).push(content);
    } else {
        if show_sender && !place.last {
            line = line.push(widget::space::horizontal().width(Length::Fixed(28.0)));
        } else if show_sender {
            let name = sender(model, message);
            let avatar = look::avatar(model.avatar(&message.sender), &name, 28.0);
            line = line.push(
                widget::button::custom(avatar)
                    .class(cosmic::theme::Button::Transparent)
                    .name(name)
                    .on_press(Action::OpenInfo(message.sender.clone()).into())
                    .padding(0),
            );
        }
        line = line.push(content).push(controls);
    }
    let hovered = name.clone();
    let exit = crate::model::edit("leave message", move |model| {
        if model.value("message-hover") == name {
            model.values.remove("message-hover");
        }
    });
    let area = widget::mouse_area(widget::container(line).width(Length::Fill).align_x(
        if message.from_me {
            Alignment::End
        } else {
            Alignment::Start
        },
    ))
    .on_exit(exit);
    sweeps(area, message, Some(hovered))
}

/// The message whose bubble the pointer is on.
pub const BUBBLE: &str = "message-bubble";

/// The message a drag over the list began at, while the button is down.
pub const SWEEP: &str = "message-sweep";

/// Selects messages by dragging over their rows, from the one pressed to the
/// one under the pointer.
fn sweeps<'a>(
    area: cosmic::iced::widget::MouseArea<'a, Event, cosmic::Theme, cosmic::Renderer>,
    message: &Message,
    hover: Option<String>,
) -> Element<'a> {
    let selectable = cosmiczap_core::app::can_select(&message.content);
    let id = message.id.clone();
    let area = area.on_enter(crate::model::edit("pointer over message", move |model| {
        if let Some(name) = &hover {
            model.values.insert("message-hover", name.clone());
        }
        let anchor = model.value(SWEEP);
        if selectable && !anchor.is_empty() && (anchor != id || model.app.sweep.is_some()) {
            let anchor = anchor.to_owned();
            model.app.actions.push(Action::SweepMessages {
                anchor,
                to: id.clone(),
            });
        }
    }));
    if !selectable {
        return area.into();
    }
    area.on_press(press(message)).into()
}

/// Notes where a sweep would begin.
fn press(message: &Message) -> Event {
    let id = message.id.clone();
    crate::model::edit("press message row", move |model| {
        model.values.insert(SWEEP, id.clone());
    })
}

/// Room beside a bubble for its buttons.
pub const CONTROLS: f32 = 108.0;

/// What a message answers. A press goes to it.
fn quoted<'a>(model: &'a Model, quote: &'a cosmiczap_core::model::Quoted) -> Element<'a> {
    let name = if model.app.me.as_deref() == Some(&quote.sender) {
        model.tr("You")
    } else {
        model
            .app
            .display_name_or(&quote.sender, quote.sender_name.as_deref())
    };
    let mentions: Vec<_> = quote
        .mentions
        .iter()
        .map(|mention| cosmiczap_core::markup::Mention {
            user: mention.user.clone(),
            name: model.app.mention_name(&mention.id),
        })
        .collect();
    let summary = cosmiczap_core::markup::plain(&quote.summary_in(model.app.locale), &mentions);
    let label = format!("{name}: {summary}");
    let text = column()
        .spacing(1)
        .push(look::accent_text(name))
        .push(crate::views::chats::line(look::hint(summary)));
    widget::button::custom(row().spacing(8).push(look::accent_bar(32.0)).push(text))
        .class(look::inset())
        .padding([4, 10, 4, 6])
        .name(label)
        .on_press(legacy::quote_jump_action(quote).into())
        .into()
}

fn sender(model: &Model, message: &Message) -> String {
    if message.from_me {
        model.tr("You")
    } else {
        model
            .app
            .display_name_or(&message.sender, message.sender_name.as_deref())
    }
}

fn delivery(model: &Model, message: &Message) -> Delivery {
    legacy::display_delivery(
        message.status,
        message.from_me,
        ChatKind::from_id(&message.chat),
        model.app.account_receipts_off,
    )
}

fn info_action(message: &Message) -> Action {
    Action::ShowDialog(Dialog::MessageInfo {
        chat: message.chat.clone(),
        message: message.id.clone(),
    })
}

/// Keeps a bubble as wide as its clock, which would wrap under a word or two.
fn strut<'a>(model: &Model, message: &Message) -> Element<'a> {
    let marks = [&model.app.stars, &model.app.pins]
        .into_iter()
        .filter(|marks| marked(marks, message))
        .count() as f32;
    let words = if message.edited { 48.0 } else { 0.0 };
    let sent = if message.from_me { 24.0 } else { 0.0 };
    widget::space::horizontal()
        .width(Length::Fixed(62.0 + sent + words + marks * 22.0))
        .into()
}

fn footer<'a>(model: &'a Model, message: &'a Message, clickable: bool) -> Element<'a> {
    let mut marks = row();
    if marked(&model.app.stars, message) {
        marks = marks.push(look::symbol("starred-symbolic", 14));
    }
    if marked(&model.app.pins, message) {
        marks = marks.push(look::symbol("pin-symbolic", 14));
    }
    if message.edited {
        marks = marks.push(look::hint(model.tr("edited")));
    }
    if message.from_me && message.status == Delivery::Failed {
        marks = marks.push(widget::tooltip(look::hint(model.tr("Not sent")),
            widget::text(model.tr("This message could not be sent, and CosmicZap will not retry it. Send it again yourself.")),
            widget::tooltip::Position::Top));
    }
    let clock = row().push(look::hint(cosmiczap_core::util::clock(message.timestamp)));
    let clock = match delivery(model, message) {
        Delivery::None => clock,
        Delivery::Pending => clock.push(look::symbol("alarm-symbolic", 14)),
        Delivery::Failed => clock.push(look::symbol("dialog-error-symbolic", 14)),
        Delivery::Sent => clock.push(look::hint("✓")),
        Delivery::Delivered => clock.push(look::hint("✓✓")),
        Delivery::Read | Delivery::Played => clock.push(look::accent_text("✓✓")),
    };
    let clock: Element<'_> = if clickable && legacy::has_message_info(message) {
        widget::button::custom(clock)
            .class(cosmic::theme::Button::Transparent)
            .name(model.tr("Message info"))
            .padding(0)
            .on_press(info_action(message).into())
            .into()
    } else {
        clock.into()
    };
    widget::container(marks.push(clock))
        .align_x(Alignment::End)
        .width(Length::Fill)
        .into()
}

fn marked(
    marks: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    message: &Message,
) -> bool {
    marks
        .get(&message.chat)
        .is_some_and(|ids| ids.contains(&message.id))
}

/// Groups consecutive pictures at the point where the conversation lays out rows.
pub fn album<'a>(model: &'a Model, messages: &[&'a Message], place: Place) -> Element<'a> {
    if place.selected.is_some() {
        return widget::column::with_children(messages.iter().map(|m| view(model, m, place)))
            .into();
    }
    media::album(model, messages, place)
}

/// Uploads are attached to the composer until the worker files their messages.
pub fn uploads<'a>(model: &'a Model, chat: &str) -> Element<'a> {
    let mut uploads = column();
    for upload in model
        .app
        .uploads
        .iter()
        .filter(|upload| upload.chat == chat)
    {
        let name = if upload.name.is_empty() {
            model.tr("Photo")
        } else {
            upload.name.clone()
        };
        let mut amount = format!("{}%", upload.percent);
        if let Some(seconds) = upload.seconds_left {
            let remaining = model
                .tr("{time} left")
                .replace("{time}", &cosmiczap_core::util::duration(seconds));
            amount = format!("{amount} · {remaining}");
        }
        let status = if upload.percent > 0 {
            Element::from(widget::determinate_circular(
                f32::from(upload.percent) / 100.0,
            ))
        } else {
            widget::indeterminate_circular().into()
        };
        uploads = uploads.push(
            row()
                .push(status)
                .push(
                    column()
                        .push(widget::text::body(
                            model.tr("Sending {name}").replace("{name}", &name),
                        ))
                        .push(look::hint(amount)),
                )
                .push(look::icon_button(
                    "window-close-symbolic",
                    model.tr("Cancel sending {name}").replace("{name}", &name),
                    Event::Do(Action::CancelUpload(upload.id)),
                )),
        );
    }
    uploads.into()
}

/// Routes the core's keyboard request to the same popup as the row button.
pub fn settle(model: &mut Model) -> crate::model::Task {
    if let Some((chat, id)) = &model.app.open_message_menu {
        model.open.insert(format!("message-menu:{chat}:{id}"));
        model.app.actions.push(Action::MessageMenuOpened);
    }
    animation::settle(model);
    media::settle(model)
}

/// What the message's context menu offers, for lists outside the chat too.
pub fn menu(model: &Model, message: &Message) -> Vec<crate::menu::Item> {
    menus::items(model, message, None)
}
