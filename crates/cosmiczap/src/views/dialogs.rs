//! Modal surfaces backed by the core's dialog state.

#[path = "dialogs_content.rs"]
mod content;
#[path = "dialogs_crop.rs"]
mod crop;
#[path = "dialogs_people.rs"]
mod people;

use cosmic::iced::{
    Length,
    keyboard::{Key, Modifiers},
};
use cosmic::widget;
use cosmiczap_core::model::{Action, Dialog};

use crate::model::{Element, Message, Model, Task};

type Body<'a> = widget::Column<'a, Message, cosmic::Theme, cosmic::Renderer>;

pub fn view(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    let tr = |label| model.tr(label);
    let result = match app.dialog.as_ref()? {
        Dialog::Shortcuts => shortcuts(model),
        Dialog::About => surface(model, tr("About"), about(model), "Close"),
        Dialog::ConfirmUnlink => confirm(model, "Unlink this computer?", body().push(widget::text::body(tr("This removes the device from WhatsApp and deletes the chats stored here. You can link again with a new code."))), "Unlink", Some(close_after([Action::Unlink]))),
        Dialog::ConfirmRemoveAccount(id) => confirm(model, "Remove this account?", body().push(widget::text::body(tr("This unlinks the number on this computer and deletes its local chats. Other accounts stay."))), "Remove", Some(close_after([Action::RemoveAccount(id.clone())]))),
        Dialog::ConfirmClearMediaCache(id) => {
            let account = app.accounts.iter().find(|account| account.id == *id)
                .map(|account| account.display_label(app.locale)).unwrap_or_default();
            confirm(model, "Clear the media cache?", body()
                .push(widget::text::body(tr("This deletes the photos, videos, stickers and files {account} downloaded to this computer. Messages stay, and attachments download again when you open them, while WhatsApp still has them.").replace("{account}", &account)))
                .push(widget::text::body(tr("Files in a download folder you chose are kept."))),
                "Clear", Some(close_after([Action::ClearMediaCache(id.clone())])))
        }
        Dialog::ConfirmClearCallLog(id) => confirm(model, "Clear call history?", body().push(widget::text::body(tr("This clears all calls for this account from the Calls list on this computer. Call entries in chats and the history on your phone stay. New calls will appear here."))), "Clear", Some(close_after([Action::ClearCallLog(id.clone())]))),
        Dialog::PairWithPhone => people::pair(model),
        Dialog::NewChat => people::new_chat(model),
        Dialog::NewContact => people::new_contact(model),
        Dialog::UnlockLockedChats => people::unlock(model),
        Dialog::ConfirmLockChat(id) => {
            let mut actions = vec![Action::SetLocked(id.clone(), true), Action::CloseDialog];
            if app.settings.chat_lock_code_hash.is_none() {
                actions.push(Action::OpenLockedFolder);
            }
            confirm(model, "Lock this chat?", body().push(widget::text::body(tr("This moves the chat to the Locked tab, hiding it from the normal chat list, search, unread badges, and notifications. The lock status also syncs to your phone. Open Locked with a separate local CosmicZap code to read it."))), "Lock chat", Some(batch(actions)))
        }
        Dialog::BlockedContacts => people::blocked(model),
        Dialog::ConfirmBlock { chat, blocked, .. } => {
            let (title, description, label) = if *blocked {
                ("Block contact?", "Block {name}? You will no longer receive their direct messages or calls. This keeps your chat history.", "Block")
            } else {
                ("Unblock contact?", "Unblock {name}? You will be able to exchange messages and calls again.", "Unblock")
            };
            confirm(model, title, body().push(widget::text::body(tr(description).replace("{name}", &people::blocked_name(model, chat)))), label,
                (app.is_connected() && app.blocklist.editable()).then(|| close_after([Action::SetBlocked { chat: chat.clone(), blocked: *blocked }])))
        }
        Dialog::Labels => people::labels(model),
        Dialog::ConfirmDeleteChat(id) | Dialog::ConfirmClearChat(id) => {
            let (title, description, label, action) = if matches!(&app.dialog, Some(Dialog::ConfirmDeleteChat(_))) {
                ("Delete chat?", "This deletes your chat with {name}, including all messages, on this computer and on your phone. It cannot be undone.", "Delete", Action::DeleteChat(id.clone()))
            } else {
                ("Clear chat?", "This clears every message in your chat with {name}, including downloaded media, on this computer and on your phone. The chat itself stays. It cannot be undone.", "Clear chat", Action::ClearChat(id.clone()))
            };
            let name = app.chat(id).map(|chat| chat.name.clone()).unwrap_or_else(|| tr("this chat"));
            confirm(model, title, body().push(widget::text::body(tr(description).replace("{name}", &name))), label, Some(close_after([action])))
        }
        Dialog::ExportChat { chat, include_media } => content::export(model, chat, *include_media),
        Dialog::ConfirmLeaveGroup(id) => leave(model, id),
        Dialog::ConfirmDeleteMessage { chat, message, for_everyone } => delete(model, chat, std::slice::from_ref(message), *for_everyone, false),
        Dialog::ConfirmDeleteSelection { chat, messages, for_everyone } => delete(model, chat, messages, *for_everyone, true),
        Dialog::ConfirmRemoveStickerPack { name, dir } => confirm(model, "Remove sticker pack?", body().push(widget::text::body(tr("This deletes \"{name}\" and its stickers from this computer. To use it again, import it again.").replace("{name}", name))), "Remove", Some(close_after([Action::DeleteStickerPack(dir.clone())]))),
        Dialog::Forward { messages, .. } => people::forward(model, messages),
        Dialog::CreatePoll(chat) => content::poll(model, chat),
        Dialog::SendLocation(chat) => content::location(model, chat),
        Dialog::SendContact(chat) => people::send_contact(model, chat),
        Dialog::PollResults { chat, message } => content::poll_results(model, chat, message),
        Dialog::InteractiveList { chat, message, button } => content::interactive(model, chat, message, *button),
        Dialog::JoinGroup => people::join_group(model),
        Dialog::ConfirmStartOver => confirm(model, "Start over?", body()
            .push(widget::text::body(tr("CosmicZap keeps your unreadable archive as a separate file, creates a new one, and asks you to link again. Linking again brings back recent history from your phone. Afterwards, remove the old CosmicZap entry under Linked devices on your phone.")))
            .push(widget::text::body(tr("If you can restore the original keyring instead, choose Cancel and Try again: nothing is lost that way."))),
            "Start over", Some(close_after([Action::StartOverArchive]))),
        Dialog::StickerPack => content::sticker_pack(model),
        Dialog::StickerMaker => content::sticker_maker(model),
        Dialog::MessageInfo { chat, message } => content::message_info(model, chat, message),
        Dialog::AddGroupMembers(_) => people::new_group(model),
        Dialog::ConfirmResetInviteLink(chat) => action_dialog(model, "Reset the invite link?", body().push(widget::text::body(tr("The current link will stop working, and nobody can join with it any more. A new link replaces it."))), "Reset link", Some(Action::ResetInviteLink(chat.clone()).into())),
        Dialog::ConfirmRemoveMember { chat, member } => action_dialog(model, "Remove from the group?", body().push(widget::text::body(tr("{name} will no longer receive messages from {group}. You can add them again later.").replace("{name}", &app.display_name(member)).replace("{group}", &app.chat_title_of(chat)))), "Remove", Some(Action::ChangeGroupMember { chat: chat.clone(), member: member.clone(), change: cosmiczap_core::group_admin::MemberChange::Remove }.into())),
        Dialog::ConfirmCallWithoutProxy { chat, video, proxy } => action_dialog(model, "Call without the proxy?", body().push(widget::text::body(cosmiczap_core::ui::dialogs::proxy_skipped_by_calls(app.locale))), "Call anyway", Some(Action::CallWithoutProxy { chat: chat.clone(), video: *video, proxy: *proxy }.into())),
        Dialog::ConfirmJoinCallLink { token, video, proxy } => {
            let mut rows = body().push(widget::text::body(tr(if *video {
                "This link joins a video call. Your microphone and camera turn on as you join."
            } else {
                "This link joins a voice call. Your microphone turns on as you join."
            })));
            if proxy.is_some() {
                rows = rows.push(widget::text::body(cosmiczap_core::ui::dialogs::proxy_skipped_by_calls(app.locale)));
            }
            action_dialog(model, "Join the call?", rows, "Join", Some(Action::JoinCallLink { token: token.clone(), video: *video, proxy: *proxy }.into()))
        }
    };
    Some(result)
}

fn body<'a>() -> Body<'a> {
    widget::column::with_capacity(6)
        .spacing(cosmic::theme::spacing().space_xs)
        .width(Length::Fill)
}

fn batch(actions: impl IntoIterator<Item = Action>) -> Message {
    Message::Batch(actions.into_iter().map(Message::Do).collect())
}

fn close_after(actions: impl IntoIterator<Item = Action>) -> Message {
    batch(actions.into_iter().chain([Action::CloseDialog]))
}

fn frame<'a>(
    model: &Model,
    title: String,
    rows: Body<'a>,
    cancel: &'static str,
) -> widget::dialog::Dialog<'a, Message> {
    widget::dialog()
        .title(title)
        .width(Length::Fill)
        .max_width((model.size.width - 24.0).clamp(280.0, 520.0))
        .control(
            widget::container(
                widget::scrollable(widget::container(rows).padding([0, 14, 0, 0]))
                    .height(Length::Shrink),
            )
            .max_height((model.size.height - 160.0).max(100.0)),
        )
        .secondary_action(button(model, cancel, Action::CloseDialog))
}

fn surface<'a>(model: &Model, title: String, rows: Body<'a>, cancel: &'static str) -> Element<'a> {
    frame(model, title, rows, cancel).into()
}

fn confirm<'a>(
    model: &Model,
    title: &'static str,
    rows: Body<'a>,
    label: &'static str,
    action: Option<Message>,
) -> Element<'a> {
    frame(model, model.tr(title), rows, "Cancel")
        .primary_action(widget::button::destructive(model.tr(label)).on_press_maybe(action))
        .into()
}

fn action_dialog<'a>(
    model: &Model,
    title: &'static str,
    rows: Body<'a>,
    label: &'static str,
    action: Option<Message>,
) -> Element<'a> {
    frame(model, model.tr(title), rows, "Cancel")
        .primary_action(widget::button::suggested(model.tr(label)).on_press_maybe(action))
        .into()
}

fn button<'a>(
    model: &Model,
    label: &'static str,
    action: impl Into<Message>,
) -> widget::button::TextButton<'a, Message> {
    widget::button::standard(model.tr(label)).on_press(action.into())
}

fn leave<'a>(model: &Model, id: &str) -> Element<'a> {
    let chat = model.app.chat(id);
    let channel = chat.is_some_and(cosmiczap_core::model::Chat::is_channel);
    let mut rows = body().push(widget::text::body(model.tr(
        "You will not receive new messages. The local history stays on this computer.",
    )));
    rows = rows.push(
        widget::button::destructive(model.tr(if channel {
            "Leave channel"
        } else {
            "Leave group"
        }))
        .on_press(
            Action::LeaveGroup {
                chat: id.to_owned(),
                archive: false,
            }
            .into(),
        ),
    );
    if !chat.is_some_and(|chat| chat.archived) {
        rows = rows.push(button(
            model,
            if channel {
                "Leave channel and archive"
            } else {
                "Leave group and archive"
            },
            Action::LeaveGroup {
                chat: id.to_owned(),
                archive: true,
            },
        ));
    }
    surface(
        model,
        model.tr(if channel {
            "Leave this channel?"
        } else {
            "Leave this group?"
        }),
        rows,
        "Cancel",
    )
}

fn delete<'a>(
    model: &Model,
    chat: &str,
    messages: &[String],
    everyone: bool,
    selection: bool,
) -> Element<'a> {
    let context = match (everyone, selection) {
        (false, false) => model.tr("This removes the message from your phone and linked devices. Other people keep their copy. Connect to WhatsApp to delete it. This cannot be undone."),
        (true, false) => model.tr("Everyone in this chat will see \"This message was deleted\" instead. It cannot be undone."),
        (false, true) => model.tr("This removes these messages from your phone and linked devices. Other people keep their copy. Connect to WhatsApp to delete them. This cannot be undone."),
        (true, true) => cosmiczap_core::i18n::ngettext(model.app.locale,
            "Everyone in this chat will see \"This message was deleted\" in place of the selected message. This cannot be undone.",
            "Everyone in this chat will see \"This message was deleted\" in place of the selected messages. This cannot be undone.",
            messages.len() as u32).into_owned(),
    };
    let actions = messages
        .iter()
        .map(|id| {
            if everyone {
                Action::DeleteForEveryone {
                    chat: chat.to_owned(),
                    id: id.clone(),
                }
            } else {
                Action::DeleteForMe {
                    chat: chat.to_owned(),
                    id: id.clone(),
                }
            }
        })
        .chain(selection.then_some(Action::CancelSelection));
    let mut rows = body();
    if selection {
        rows = rows.push(widget::text::body(count(model, messages.len())));
    }
    confirm(
        model,
        if everyone {
            "Delete for everyone?"
        } else {
            "Delete for me?"
        },
        rows.push(widget::text::body(context)),
        "Delete",
        Some(close_after(actions)),
    )
}

fn count(model: &Model, count: usize) -> String {
    cosmiczap_core::i18n::ngettext(
        model.app.locale,
        "{count} selected message",
        "{count} selected messages",
        count as u32,
    )
    .replace("{count}", &count.to_string())
}

fn shortcuts(model: &Model) -> Element<'_> {
    use cosmiczap_core::ui::keys::{SHORTCUTS, does, label};
    let mut rows = body();
    for (keys, what) in SHORTCUTS {
        rows = rows.push(
            widget::row::with_children(vec![
                widget::text::heading(label(keys))
                    .width(Length::FillPortion(2))
                    .into(),
                widget::text::body(does(model.app.locale, what))
                    .width(Length::FillPortion(3))
                    .into(),
            ])
            .spacing(cosmic::theme::spacing().space_xs),
        );
    }
    rows = rows.push(
        widget::toggler(model.app.settings.show_shortcut_hints)
            .label(model.tr("Show shortcut hints under the message box"))
            .on_toggle(|value| Action::SetShortcutHints(value).into()),
    );
    surface(model, model.tr("Keyboard shortcuts"), rows, "Close")
}

pub(super) fn about(model: &Model) -> Body<'static> {
    body().push(widget::text::heading(model.tr("CosmicZap")))
        .push(widget::text::body(model.tr("Version {version}").replace("{version}", env!("CARGO_PKG_VERSION"))))
        .push(widget::text::body(model.tr("CosmicZap is built from ZapFast by Carmine Paolino and contributors. It is MIT licensed and not affiliated with WhatsApp or Meta.")))
        .push(widget::text::body(model.tr("This is an unofficial client. Using it may be against WhatsApp's terms of service and could get an account suspended.")))
        .push(button(model, "Source code", Action::OpenUrl("https://github.com/gumbarros/CosmicZap".into())))
        .push(button(model, "ZapFast", Action::OpenUrl("https://github.com/crmne/zapfast".into())))
        .push(button(model, "fastframe", Action::OpenUrl("https://fastframe.dev".into())))
        .push(button(model, "whatsapp-rust", Action::OpenUrl("https://github.com/oxidezap/whatsapp-rust".into())))
        .push(widget::button::link(model.tr("Built with love by {name}").replace("{name}", cosmiczap_core::ui::widgets::AUTHOR))
            .on_press(Action::OpenUrl(cosmiczap_core::ui::widgets::AUTHOR_URL.into()).into()))
}

pub fn key(model: &mut Model, key: &Key, modifiers: Modifiers, captured: bool) -> Option<Task> {
    use cosmic::iced::keyboard::key::Named;
    if captured || modifiers != Modifiers::empty() {
        return None;
    }
    if *key == Key::Named(Named::Escape) && model.app.send_contact_picked.is_some() {
        model.app.actions.push(Action::BackToContacts);
        return Some(Task::none());
    }
    None
}

pub fn settle(model: &mut Model) -> Task {
    people::settle(model)
}
