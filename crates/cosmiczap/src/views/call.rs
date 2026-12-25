//! The live call and the strip that keeps it reachable from any page.

use std::path::Path;

use cosmic::iced::{Alignment, Length};
use cosmic::{theme, widget};
use cosmiczap_core::calls::{
    CallPhase, CallUpdate, DeviceKind, Participant, PeerAudio, SilenceReason,
};
use cosmiczap_core::model::{Action, Contact, Dialog};
use cosmiczap_core::ui::{call as labels, dialogs::proxy_skipped_by_calls};

use crate::{
    look, menu,
    model::{Element, Message, Model, Task, edit},
};

const LOCAL: &str = "call-local";
const REMOTE: &str = "call-remote";
const MEMBER: &str = "call-member:";
const NAME: &str = "call-name";
const CALLER: &str = "call-caller";
const DEVICES: [&str; 3] = ["call-microphone", "call-camera", "call-speaker"];

pub fn surface(model: &Model) -> Option<Element<'_>> {
    if let Some(call) = model
        .app
        .call
        .as_ref()
        .filter(|_| !model.app.call_surface_hidden)
    {
        return Some(if call.phase == CallPhase::Incoming {
            incoming(model, call)
        } else {
            live(model, call)
        });
    }
    confirmation(model)
}

/// Use the same core dialogs when the shared frontend has no renderer for them.
fn confirmation(model: &Model) -> Option<Element<'_>> {
    let (title, mut body, button, action, close) = match model.app.dialog.as_ref()? {
        Dialog::ConfirmClearCallLog(account) => (
            "Clear call history?",
            model.tr("This clears all calls for this account from the Calls list on this computer. Call entries in chats and the history on your phone stay. New calls will appear here."),
            "Clear",
            Action::ClearCallLog(account.clone()),
            true,
        ),
        Dialog::ConfirmCallWithoutProxy { chat, video, proxy } => (
            "Call without the proxy?",
            proxy_skipped_by_calls(model.app.locale),
            "Call anyway",
            Action::CallWithoutProxy { chat: chat.clone(), video: *video, proxy: *proxy },
            false,
        ),
        Dialog::ConfirmJoinCallLink { token, video, proxy } => (
            "Join the call?",
            model.tr(if *video {
                "This link joins a video call. Your microphone and camera turn on as you join."
            } else {
                "This link joins a voice call. Your microphone turns on as you join."
            }),
            "Join",
            Action::JoinCallLink { token: token.clone(), video: *video, proxy: *proxy },
            false,
        ),
        _ => return None,
    };
    if super::dialogs::view(model).is_some() {
        return None;
    }
    if matches!(
        model.app.dialog,
        Some(Dialog::ConfirmJoinCallLink { proxy: Some(_), .. })
    ) {
        body.push_str("\n\n");
        body.push_str(&proxy_skipped_by_calls(model.app.locale));
    }
    let press = if close {
        Message::Batch(vec![action.into(), Message::Do(Action::CloseDialog)])
    } else {
        action.into()
    };
    let dialog: Element<'_> = widget::dialog()
        .title(model.tr(title))
        .body(body)
        .max_width(380)
        .primary_action(widget::button::destructive(model.tr(button)).on_press(press))
        .secondary_action(
            widget::button::standard(model.tr("Cancel")).on_press(Message::Do(Action::CloseDialog)),
        )
        .into();
    Some(
        widget::container(dialog)
            .center(Length::Fill)
            .padding(theme::spacing().space_xs)
            .into(),
    )
}

pub fn strip(model: &Model) -> Option<Element<'_>> {
    let call = model
        .app
        .call
        .as_ref()
        .filter(|_| model.app.call_surface_hidden)?;
    let live = call.phase.is_live();
    let words = widget::column::with_children(vec![
        widget::text::body(peer(model)).into(),
        look::hint(labels::status(model.app.locale, call)).into(),
    ]);
    let lead = widget::row::with_children(vec![
        look::symbol(
            if call.video {
                "camera-video-symbolic"
            } else {
                "call-start-symbolic"
            },
            16,
        ),
        words.into(),
    ])
    .align_y(Alignment::Center)
    .spacing(theme::spacing().space_xxs)
    .width(Length::Fill);
    let lead: Element<'_> = if live {
        widget::button::custom(lead)
            .width(Length::Fill)
            .class(theme::Button::Text)
            .name(model.tr("Return to the call"))
            .on_press(Message::Do(Action::ReturnToCall))
            .into()
    } else {
        lead.into()
    };
    let row = widget::row::with_capacity(3)
        .push(lead)
        .push_maybe(live.then(|| {
            look::icon_button(
                "go-up-symbolic",
                model.tr("Return to the call"),
                Message::Do(Action::ReturnToCall),
            )
        }))
        .push_maybe(live.then(|| {
            look::icon_button(
                "call-stop-symbolic",
                model.tr("Hang up"),
                Message::Do(Action::HangupCall),
            )
        }))
        .align_y(Alignment::Center);
    Some(
        widget::container(row)
            .padding(theme::spacing().space_xxs)
            .class(theme::Container::Card)
            .into(),
    )
}

fn peer(model: &Model) -> String {
    if model.app.call_is_private() {
        model.tr("Locked chat")
    } else {
        model.value(NAME).to_owned()
    }
}

fn owner(model: &Model) -> &cosmiczap_core::account::Account {
    model
        .app
        .call_account
        .as_ref()
        .and_then(|id| model.app.accounts.iter().find(|account| &account.id == id))
        .unwrap_or_else(|| model.app.account())
}

fn picture<'a>(model: &'a Model, id: &str) -> Option<&'a Path> {
    if model.app.call_is_private() {
        return None;
    }
    let account = owner(model);
    if account.id == model.app.account().id {
        return model.avatar(id);
    }
    account.avatars.get(id).and_then(Option::as_deref)
}

fn person_name(model: &Model, id: &str) -> String {
    let account = owner(model);
    if account.id == model.app.account().id {
        return model.app.display_name(id);
    }
    account
        .contacts
        .get(id)
        .and_then(Contact::label)
        .or_else(|| {
            account
                .chats
                .iter()
                .find(|chat| chat.id == id && !chat.name.is_empty())
                .map(|chat| chat.name.clone())
        })
        .or_else(|| cosmiczap_core::model::phone_of(id).map(cosmiczap_core::util::phone))
        .unwrap_or_else(|| model.tr("Unknown"))
}

fn peer_picture(model: &Model, call: &CallUpdate, size: f32) -> Element<'static> {
    if call.group.as_ref().is_some_and(|group| group.link) {
        look::symbol("insert-link-symbolic", size as u16)
    } else {
        look::avatar(picture(model, &call.chat), &peer(model), size)
    }
}

fn incoming<'a>(model: &'a Model, call: &CallUpdate) -> Element<'a> {
    let spacing = theme::spacing();
    let proxy = model.app.call_proxy_confirmation();
    let answering = model.app.call_being_answered();
    let mut body = widget::column::with_capacity(5)
        .align_x(Alignment::Center)
        .spacing(spacing.space_s);
    let (label, answer) = if let Some(proxy) = proxy {
        body = body
            .push(widget::text::title3(model.tr("Answer without the proxy?")))
            .push(widget::text::body(proxy_skipped_by_calls(model.app.locale)));
        (
            "Answer anyway",
            Action::AnswerCallWithoutProxy(call.generation, proxy),
        )
    } else {
        let caller = model.value(CALLER);
        body = body
            .push(peer_picture(model, call, 112.0))
            .push(widget::text::title2(peer(model)))
            .push(widget::text::body(labels::incoming_text(
                model.app.locale,
                call,
                (!caller.is_empty()).then_some(caller),
            )));
        if model.app.call_proxy_to_confirm().is_some() {
            body = body.push(look::hint(proxy_skipped_by_calls(model.app.locale)));
        }
        if let Some(group) = call.group.as_ref().filter(|_| !model.app.call_is_private()) {
            let mut faces: Vec<_> = group
                .joined()
                .take(5)
                .map(|person| {
                    look::avatar(
                        picture(model, &person.id),
                        &person_name(model, &person.id),
                        36.0,
                    )
                })
                .collect();
            let extra = group.joined().count().saturating_sub(5);
            if extra > 0 {
                faces.push(look::hint(format!("+{extra}")).into());
            }
            body = body.push(
                widget::row::with_children(faces)
                    .align_y(Alignment::Center)
                    .spacing(spacing.space_xxxs),
            );
        }
        ("Accept", Action::AnswerCall)
    };
    let buttons = widget::flex_row(vec![
        widget::button::destructive(model.tr("Decline"))
            .on_press(Message::Do(Action::DeclineCall))
            .into(),
        widget::button::suggested(model.tr(label))
            .on_press_maybe((!answering).then_some(answer.into()))
            .into(),
    ])
    .spacing(spacing.space_s);
    widget::column::with_children(vec![
        widget::container(widget::scrollable(body.max_width(420)))
            .center(Length::Fill)
            .into(),
        widget::container(buttons)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .into(),
    ])
    .padding(spacing.space_m)
    .spacing(spacing.space_s)
    .height(Length::Fill)
    .into()
}

fn live<'a>(model: &'a Model, call: &CallUpdate) -> Element<'a> {
    let spacing = theme::spacing();
    let full = model.app.call_fullscreen;
    let header = widget::row::with_capacity(3)
        .push_maybe(call.phase.is_live().then(|| {
            look::icon_button(
                "go-previous-symbolic",
                model.tr("Hide the call screen"),
                Message::Do(Action::LeaveCallSurface),
            )
        }))
        .push(
            widget::column::with_children(vec![
                widget::text::title3(peer(model)).into(),
                look::hint(labels::status(model.app.locale, call)).into(),
            ])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .push(look::icon_button(
            if full {
                "view-restore-symbolic"
            } else {
                "view-fullscreen-symbolic"
            },
            model.tr(if full {
                "Exit full screen"
            } else {
                "Full screen"
            }),
            Message::Do(Action::ToggleCallFullscreen),
        ))
        .align_y(Alignment::Center);
    let mut content = widget::column::with_capacity(5)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .spacing(spacing.space_xs);
    let private = model.app.call_is_private();
    if let Some(group) = call
        .group
        .as_ref()
        .filter(|group| !private && !group.participants.is_empty())
    {
        content = content.push(tiles(model, call, &group.participants));
    } else if call.video && call.remote_video && !private && model.frames.contains_key(REMOTE) {
        let height = (model.size.height * 0.54).clamp(96.0, 640.0);
        if let Some(remote) = frame(model, REMOTE, Length::Fill, height) {
            let mut layers = vec![remote];
            if call.camera_on
                && let Some(local) = frame(model, LOCAL, 144.0, 96.0)
            {
                layers.push(
                    widget::container(local)
                        .width(Length::Fill)
                        .align_x(Alignment::End)
                        .padding(spacing.space_xxs)
                        .into(),
                );
            }
            content = content.push(cosmic::iced::widget::stack(layers));
        }
    } else {
        content = content
            .push(widget::space::vertical().height(Length::Fixed(model.size.height * 0.16)))
            .push(peer_picture(model, call, 144.0));
        if call.camera_on && call.video {
            content = content.push_maybe(frame(model, LOCAL, 144.0, 96.0));
        }
    }
    if call.video_requested {
        content = content.push(look::accent_text(
            model.tr("Wants to switch to video: turn on your camera to answer"),
        ));
    }
    if call.video && call.phase == CallPhase::Active && !call.remote_video && call.group.is_none() {
        content = content.push(look::hint(model.tr("Their camera is off")));
    }
    for lost in &call.lost_devices {
        let template = match lost.kind {
            DeviceKind::Microphone => {
                "Microphone “{name}” is not available; using the system default"
            }
            DeviceKind::Speaker => "Speaker “{name}” is not available; using the system default",
            DeviceKind::Camera => "Camera “{name}” is not available",
        };
        content = content.push(look::hint(model.tr(template).replace("{name}", &lost.name)));
    }
    if let Some(audio) = call.peer_audio {
        content = content.push(look::hint(model.tr(match audio {
            PeerAudio::Stalled => "No audio is arriving from this call",
            PeerAudio::Silent(SilenceReason::NoDecoder) => "This call's audio cannot be decoded",
            PeerAudio::Silent(_) => "The other side's audio is not getting through",
        })));
    }
    widget::column::with_children(vec![
        header.into(),
        widget::scrollable(content).height(Length::Fill).into(),
        widget::container(controls(model, call))
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .into(),
    ])
    .height(Length::Fill)
    .padding(spacing.space_s)
    .spacing(spacing.space_s)
    .into()
}

fn frame(
    model: &Model,
    name: &str,
    width: impl Into<Length>,
    height: f32,
) -> Option<Element<'static>> {
    Some(
        widget::image(model.frames.get(name)?.handle.clone())
            .width(width)
            .height(height)
            .into(),
    )
}

fn tiles(model: &Model, call: &CallUpdate, people: &[Participant]) -> Element<'static> {
    let mut ordered: Vec<_> = people.iter().filter(|p| p.joined).map(Some).collect();
    ordered.push(None);
    ordered.extend(people.iter().filter(|p| !p.joined).map(Some));
    let extra = if ordered.len() > 12 {
        ordered.len() - 11
    } else {
        0
    };
    let width = (model.size.width / 3.0 - 20.0).clamp(96.0, 240.0);
    let height = width * 0.75;
    let mut tiles: Vec<_> = ordered
        .into_iter()
        .take(if extra > 0 { 11 } else { 12 })
        .map(|person| {
            let (name, image, invited, muted) = if let Some(person) = person {
                let name = person_name(model, &person.id);
                let image = person
                    .video
                    .then(|| frame(model, &format!("{MEMBER}{}", person.id), width, height))
                    .flatten()
                    .unwrap_or_else(|| look::avatar(picture(model, &person.id), &name, 56.0));
                (name, image, !person.joined, false)
            } else {
                let name = model.tr("You");
                let image = (call.video && call.camera_on)
                    .then(|| frame(model, LOCAL, width, height))
                    .flatten()
                    .unwrap_or_else(|| {
                        look::avatar(
                            owner(model).me.as_deref().and_then(|id| picture(model, id)),
                            &name,
                            56.0,
                        )
                    });
                (name, image, false, call.muted)
            };
            let words = widget::row::with_children(vec![widget::text::body(name).into()])
                .push_maybe(muted.then(|| {
                    widget::tooltip(
                        look::symbol("microphone-sensitivity-muted-symbolic", 16),
                        widget::text::caption(model.tr("Unmute")),
                        widget::tooltip::Position::Bottom,
                    )
                }))
                .spacing(theme::spacing().space_xxxs)
                .align_y(Alignment::Center);
            widget::container(
                widget::column::with_capacity(3)
                    .push(image)
                    .push(words)
                    .push_maybe(invited.then(|| look::hint(model.tr("Invited"))))
                    .align_x(Alignment::Center),
            )
            .width(width)
            .align_x(Alignment::Center)
            .class(theme::Container::Card)
            .into()
        })
        .collect();
    if extra > 0 {
        tiles.push(
            widget::container(widget::text::title3(format!("+{extra}")))
                .center(width)
                .class(theme::Container::Card)
                .into(),
        );
    }
    widget::flex_row(tiles)
        .spacing(theme::spacing().space_xxs)
        .into()
}

fn controls(model: &Model, call: &CallUpdate) -> Element<'static> {
    let connected = call.phase.is_connected();
    let camera = call.group.is_none() || call.video;
    let camera_label = if !call.video {
        "Start video"
    } else if call.camera_on {
        "Turn the camera off"
    } else {
        "Turn the camera on"
    };
    let mut row = widget::row::with_capacity(7).align_y(Alignment::Center);
    row = row
        .push(look::icon_button(
            if call.muted {
                "microphone-sensitivity-muted-symbolic"
            } else {
                "audio-input-microphone-symbolic"
            },
            model.tr(if call.muted { "Unmute" } else { "Mute" }),
            connected.then(|| Message::Do(Action::SetCallMuted(!call.muted))),
        ))
        .push(device(model, call, DeviceKind::Microphone));
    if camera {
        row = row
            .push(look::icon_button(
                if call.video && !call.camera_on {
                    "camera-disabled-symbolic"
                } else {
                    "camera-video-symbolic"
                },
                model.tr(camera_label),
                connected.then(|| Message::Do(Action::SetCallCamera(!call.camera_on))),
            ))
            .push(device(model, call, DeviceKind::Camera));
    }
    row.push(look::icon_button(
        if call.speaker_muted {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-high-symbolic"
        },
        model.tr(if call.speaker_muted {
            "Turn the speaker on"
        } else {
            "Turn the speaker off"
        }),
        connected.then(|| Message::Do(Action::SetCallSpeakerMuted(!call.speaker_muted))),
    ))
    .push(device(model, call, DeviceKind::Speaker))
    .push(look::icon_button(
        "call-stop-symbolic",
        model.tr("Hang up"),
        call.phase
            .is_live()
            .then_some(Message::Do(Action::HangupCall)),
    ))
    .into()
}

fn device(model: &Model, call: &CallUpdate, kind: DeviceKind) -> Element<'static> {
    let devices = &model.app.call_devices;
    let (key, title, label, default, selected, found, action) = match kind {
        DeviceKind::Microphone => (
            DEVICES[0],
            "Microphone",
            "Choose a microphone",
            "System default",
            call.microphone.as_deref(),
            devices
                .microphones
                .iter()
                .map(|d| (&d.id, &d.label))
                .collect::<Vec<_>>(),
            Action::SetCallMicrophone as fn(Option<String>) -> Action,
        ),
        DeviceKind::Camera => (
            DEVICES[1],
            "Camera",
            "Choose a camera",
            "First camera",
            call.camera
                .as_deref()
                .or(model.app.settings.devices.camera.as_deref()),
            devices.cameras.iter().map(|d| (&d.id, &d.label)).collect(),
            Action::SetCallCameraDevice as fn(Option<String>) -> Action,
        ),
        DeviceKind::Speaker => (
            DEVICES[2],
            "Speaker",
            "Choose a speaker",
            "System default",
            call.speaker.as_deref(),
            devices.speakers.iter().map(|d| (&d.id, &d.label)).collect(),
            Action::SetCallSpeaker as fn(Option<String>) -> Action,
        ),
    };
    let trigger = look::icon_button(
        "pan-down-symbolic",
        model.tr(label),
        call.phase.is_live().then(|| {
            edit("call device menu", move |model| {
                let open = model.open.contains(key);
                for key in DEVICES {
                    model.open.remove(key);
                }
                if !open {
                    model.open.insert(key.to_owned());
                }
            })
        }),
    );
    menu::button(model, key, trigger, || {
        let select = |device| {
            Message::Batch(vec![
                action(device).into(),
                edit("close call device menu", move |model| {
                    model.open.remove(key);
                }),
            ])
        };
        let mut choices = vec![menu::choice(
            model.tr(default),
            selected.is_none(),
            select(None),
        )];
        choices.extend(found.into_iter().map(|(id, label)| {
            menu::choice(
                label.clone(),
                selected == Some(id),
                select(Some(id.clone())),
            )
        }));
        vec![menu::Item::Folder(model.tr(title), choices)]
    })
}

/// The shell already calls this hook after every core frame, so sidebar
/// focus and status playback can settle without changing the shared router.
pub fn settle(model: &mut Model) -> Task {
    super::updates::settle(model);
    settle_call(model);
    Task::batch([
        super::calls::settle(model),
        super::communities::settle(model),
    ])
}

fn settle_call(model: &mut Model) {
    model.app.call_surface_raise = false;
    let visible = model.app.call.is_some() && !model.app.app_lock.is_locked();
    model.values.remove(CALLER);
    model.values.remove(NAME);
    if visible {
        let name = model.app.call_name();
        model.values.insert(NAME, name);
    }
    if !visible || model.app.call_surface_hidden {
        model
            .frames
            .retain(|key, _| key != LOCAL && key != REMOTE && !key.starts_with(MEMBER));
        for key in DEVICES {
            model.open.remove(key);
        }
        model.app.call_device_menu_open = false;
        return;
    }
    if !model
        .app
        .call
        .as_ref()
        .is_some_and(|call| call.phase.is_live() && call.phase != CallPhase::Incoming)
    {
        for key in DEVICES {
            model.open.remove(key);
        }
    }
    #[cfg(feature = "demo")]
    if let Some(kind) = model.app.open_call_device_menu.take() {
        let key = match kind {
            DeviceKind::Microphone => DEVICES[0],
            DeviceKind::Camera => DEVICES[1],
            DeviceKind::Speaker => DEVICES[2],
        };
        model.open.insert(key.to_owned());
    }
    model.app.call_device_menu_open = DEVICES.iter().any(|key| model.open.contains(*key));
    if let Some(caller) = model.app.call_caller_name() {
        model.values.insert(CALLER, caller);
    }
    model.app.call_avatar();
    model.app.call_self();
    let people = model.app.call_people();
    let local = model.app.call_local_frame.clone();
    let private = model.app.call_is_private();
    let remote = (!private)
        .then(|| model.app.call_remote_frame.clone())
        .flatten();
    model.frames.retain(|key, _| match key.as_str() {
        LOCAL => local.is_some(),
        REMOTE => remote.is_some(),
        key => key.strip_prefix(MEMBER).is_none_or(|id| {
            !private
                && people.iter().any(|person| person.video && person.id == id)
                && model.app.call_member_frames.contains_key(id)
        }),
    });
    if let Some(local) = local {
        model.keep_video(LOCAL, &local);
    }
    if let Some(remote) = remote {
        model.keep_video(REMOTE, &remote);
    }
    for person in people.iter().filter(|person| person.video) {
        if let Some(frame) = model.app.call_member_frames.get(&person.id).cloned() {
            model.keep_video(&format!("{MEMBER}{}", person.id), &frame);
        }
    }
}
