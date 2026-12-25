//! Contact, group, label, and phone-number dialogs.

use cosmic::iced::{Alignment, Length, widget::Id};
use cosmic::widget;
use cosmiczap_core::model::{Action, Dialog, InviteState};
use cosmiczap_core::new_group::Stage;
use cosmiczap_core::ui::dialogs::{contact_choices, forwardable, shareable_contacts};
use cosmiczap_core::util::search_key;

use super::{action_dialog, body, button, close_after, count, surface};
use crate::look;
use crate::model::{Element, Message, Model, Task, edit};

const FOCUS: &str = "dialog-focus";

pub(super) fn settle(model: &mut Model) -> Task {
    let app = &mut model.app;
    if app.account_menu {
        app.account_menu = false;
        model.open.insert("accounts".into());
    }
    let id = match &app.dialog {
        Some(Dialog::PairWithPhone) => "pair-phone",
        Some(Dialog::NewContact) => "new-contact-phone",
        Some(Dialog::NewChat | Dialog::AddGroupMembers(_))
            if app
                .new_group
                .as_ref()
                .is_some_and(|draft| draft.stage == Stage::Naming) =>
        {
            "new-group-name"
        }
        Some(Dialog::NewChat | Dialog::AddGroupMembers(_)) => "new-chat-search",
        Some(Dialog::UnlockLockedChats) => "locked-code",
        Some(Dialog::SendContact(_)) if app.send_contact_picked.is_none() => "send-contact-search",
        Some(Dialog::SendContact(_)) => "send-contact-confirm",
        Some(Dialog::Forward { .. }) if !app.forward_reviewing => "forward-search",
        Some(Dialog::Labels) if app.label_editing.is_some() => "label-rename",
        Some(Dialog::Labels) => "new-label-name",
        _ => {
            model.values.remove(FOCUS);
            return Task::none();
        }
    };
    let requested = std::mem::take(&mut app.focus_send_contact);
    let previous = model.values.insert(FOCUS, id.to_owned());
    if requested || previous.as_deref() != Some(id) {
        if id == "send-contact-confirm" {
            widget::button::focus(Id::new(id))
        } else {
            widget::text_input::focus(Id::new(id))
        }
    } else {
        Task::none()
    }
}

pub(super) fn pair(model: &Model) -> Element<'_> {
    let app = &model.app;
    let submit = (app.pair_phone.chars().filter(char::is_ascii_digit).count() >= 7)
        .then(|| Message::Do(Action::PairWithPhone(app.pair_phone.clone())));
    let field = widget::text_input(model.tr("15551234567"), app.pair_phone.as_str())
        .id(Id::new("pair-phone"))
        .on_input(|value| {
            edit("pair phone", move |model| {
                model.app.pair_phone.clone_from(&value)
            })
        })
        .on_submit_maybe(submit.clone().map(|message| move |_| message.clone()));
    action_dialog(model, "Link with a phone number", body()
        .push(widget::text::body(model.tr("Enter the WhatsApp phone number with its country code. Do not include a plus sign or leading zero. You will get a code to enter on the phone.")))
        .push(widget::row::with_children(vec![widget::text::body("+").into(), field.into()]).align_y(Alignment::Center))
        .push(look::hint(model.tr("Enter the whole number, starting with the country code"))),
        "Get a code", submit)
}

pub(super) fn unlock(model: &Model) -> Element<'_> {
    let app = &model.app;
    let setup = app.settings.chat_lock_code_hash.is_none();
    let ready = !app.chat_lock_entry.trim().is_empty()
        && (!setup || app.chat_lock_entry.trim() == app.chat_lock_confirm.trim());
    let submit = ready.then(|| {
        edit("open locked chats", move |model| {
            let code = std::mem::take(&mut model.app.chat_lock_entry);
            model.app.actions.push(if setup {
                Action::CreateChatLockCode(code)
            } else {
                Action::UnlockLockedFolder(code)
            });
        })
    });
    let mut rows = body().push(widget::text::body(model.tr(if setup {
        "Choose a local code to open the Locked tab. It is separate from your phone's code. This hides chats in CosmicZap, it does not add another encryption layer."
    } else {
        "Enter your local CosmicZap code. Leaving the Locked tab or closing the window locks it again."
    }))).push(widget::secure_input(model.tr("Local code"), app.chat_lock_entry.as_str(), None, true)
        .id(Id::new("locked-code")).on_input(|value| edit("locked code", move |model| model.app.chat_lock_entry.clone_from(&value)))
        .on_submit_maybe(submit.clone().map(|message| move |_| message.clone())));
    if setup {
        rows = rows.push(
            widget::secure_input(
                model.tr("Confirm code"),
                app.chat_lock_confirm.as_str(),
                None,
                true,
            )
            .on_input(|value| {
                edit("confirm locked code", move |model| {
                    model.app.chat_lock_confirm.clone_from(&value)
                })
            })
            .on_submit_maybe(submit.clone().map(|message| move |_| message.clone())),
        );
    }
    if app.chat_lock_error {
        rows = rows.push(widget::text::body(
            model.tr("That code did not match. Try again."),
        ));
    }
    action_dialog(
        model,
        if setup {
            "Set up locked chats"
        } else {
            "Locked chats"
        },
        rows,
        if setup {
            "Set code and open"
        } else {
            "Open locked chats"
        },
        submit,
    )
}

pub(super) fn new_contact(model: &Model) -> Element<'_> {
    let app = &model.app;
    let valid = cosmiczap_core::util::international_phone_with_default(
        &app.new_contact_phone,
        app.home_region(),
    )
    .is_some_and(|number| !number.is_empty())
        && !app.new_contact_pending;
    let named = !app.new_contact_name.trim().is_empty() || !app.new_contact_last.trim().is_empty();
    let action = |save: bool| {
        Message::Do(Action::NewContact {
            phone: app.new_contact_phone.clone(),
            first: if save {
                app.new_contact_name.trim().to_owned()
            } else {
                String::new()
            },
            last: if save {
                app.new_contact_last.trim().to_owned()
            } else {
                String::new()
            },
            to_phone: Some(app.new_contact_to_phone),
        })
    };
    let mut rows = body().push(widget::text::body(model.tr("Enter a phone number with its country code. Add a name to save the contact, or leave it blank to message the number without saving it. WhatsApp uses the first name as the display name.")));
    for (id, hint, value, field) in [
        (
            "new-contact-phone",
            "+1 555 123 4567",
            app.new_contact_phone.as_str(),
            0,
        ),
        (
            "new-contact-first",
            "First name",
            app.new_contact_name.as_str(),
            1,
        ),
        (
            "new-contact-last",
            "Surname",
            app.new_contact_last.as_str(),
            2,
        ),
    ] {
        rows = rows.push(
            widget::text_input(model.tr(hint), value)
                .id(Id::new(id))
                .on_input(move |value| {
                    edit("new contact", move |model| match field {
                        0 => model.app.new_contact_phone.clone_from(&value),
                        1 => model.app.new_contact_name.clone_from(&value),
                        _ => model.app.new_contact_last.clone_from(&value),
                    })
                })
                .on_submit_maybe(valid.then(|| {
                    let submit = action(named);
                    move |_| submit.clone()
                })),
        );
    }
    rows = rows.push(
        widget::toggler(app.new_contact_to_phone)
            .label(model.tr("Also save to your phone's contacts"))
            .width(Length::Fill)
            .on_toggle(|value| {
                edit("save contact to phone", move |model| {
                    model.app.new_contact_to_phone = value
                })
            }),
    );
    if app.new_contact_pending {
        rows = rows.push(super::super::login::busy(model.tr("Checking the number…")));
    } else if !valid {
        rows = rows.push(look::hint(model.tr("Enter a phone number with its country code, using only digits, spaces, hyphens and brackets")));
    }
    if named {
        rows = rows.push(
            widget::button::suggested(model.tr("Save contact"))
                .on_press_maybe(valid.then(|| action(true))),
        );
    }
    action_dialog(
        model,
        "New contact",
        rows,
        "Message",
        valid.then(|| action(false)),
    )
}

fn person<'a>(
    model: &'a Model,
    id: &str,
    name: String,
    detail: Option<String>,
    action: Option<Message>,
) -> Element<'a> {
    widget::button::custom(
        widget::row::with_children(vec![
            look::avatar(model.avatar(id), &name, 32.0),
            widget::column::with_capacity(2)
                .push(widget::text::body(name))
                .push_maybe(detail.map(look::hint))
                .width(Length::Fill)
                .into(),
        ])
        .spacing(cosmic::theme::spacing().space_xs)
        .align_y(Alignment::Center),
    )
    .class(look::row_class())
    .width(Length::Fill)
    .on_press_maybe(action)
    .into()
}

fn start(model: &Model, id: &str) -> Action {
    Action::StartChat {
        id: id.to_owned(),
        name: model.app.display_name(id),
        dismiss_dialog: true,
    }
}

fn chat_search(model: &Model) -> widget::text_input::TextInput<'_, Message> {
    widget::search_input(
        model.tr("Search contacts"),
        model.app.new_chat_search.as_str(),
    )
    .id(Id::new("new-chat-search"))
    .on_input(|value| {
        edit("new chat search", move |model| {
            model.app.new_chat_search.clone_from(&value)
        })
    })
}

pub(super) fn new_chat(model: &Model) -> Element<'_> {
    let app = &model.app;
    if app.new_group.is_some() {
        return new_group(model);
    }
    let needle = search_key(app.new_chat_search.trim());
    let contacts = contact_choices(app, &needle);
    let target = cosmiczap_core::target::parse_link(&app.new_chat_search);
    let offer_self = app.offers_self(&needle);
    let mut field = chat_search(model);
    let link = target.map(|request| {
        let mut actions = vec![start(model, &request.chat)];
        if let Some(text) = request.text {
            actions.push(Action::PrefillComposer {
                chat: request.chat.clone(),
                text,
            });
        }
        (request.chat, super::batch(actions))
    });
    if !app.new_chat_search.trim().is_empty() {
        let submit = link
            .as_ref()
            .map(|(_, action)| action.clone())
            .or_else(|| contacts.first().map(|id| start(model, id).into()));
        field = field.on_submit_maybe(submit.map(|message| move |_| message.clone()));
    }
    let mut rows = body().push(field);
    if let Some((id, action)) = &link {
        rows = rows.push(person(
            model,
            id,
            app.display_name(id),
            None,
            Some(action.clone()),
        ));
    }
    rows = rows
        .push(button(model, "New group", Action::StartNewGroup))
        .push(button(
            model,
            "Add contact",
            Action::ShowDialog(Dialog::NewContact),
        ));
    if offer_self && let Some(id) = &app.me {
        rows = rows.push(person(
            model,
            id,
            app.self_title(),
            Some(model.tr("Message yourself")),
            Some(Action::MessageYourself.into()),
        ));
    }
    if contacts.is_empty() && !offer_self && link.is_none() {
        rows = rows.push(look::hint(model.tr("No matching contacts")));
    }
    for id in contacts {
        rows = rows.push(person(
            model,
            &id,
            app.display_name(&id),
            cosmiczap_core::model::phone_of(&id).map(cosmiczap_core::util::phone),
            Some(start(model, &id).into()),
        ));
    }
    surface(model, model.tr("New chat"), rows, "Close")
}

pub(super) fn send_contact<'a>(model: &'a Model, chat: &str) -> Element<'a> {
    let app = &model.app;
    if let Some(contact) = &app.send_contact_picked {
        let name = app.card_name(contact);
        let caption = model
            .tr("Send {contact}'s contact to {chat}?")
            .replace("{contact}", &name)
            .replace("{chat}", &app.chat_title_of(chat));
        let details = cosmiczap_core::model::phone_of(contact).map(cosmiczap_core::util::phone);
        let rows = body()
            .push(look::avatar(model.avatar(contact), &name, 48.0))
            .push(widget::text::heading(name.clone()))
            .push_maybe(details.map(look::hint))
            .push(widget::text::body(caption))
            .push(
                widget::button::suggested(model.tr("Send"))
                    .id(Id::new("send-contact-confirm"))
                    .on_press(close_after([Action::SendContact {
                        account: app.account().id.clone(),
                        chat: chat.to_owned(),
                        contact: contact.clone(),
                        name,
                    }])),
            );
        return surface(model, model.tr("Send contact"), rows, "Cancel");
    }
    let contacts: Vec<_> = shareable_contacts(app, &search_key(app.send_contact_search.trim()))
        .into_iter()
        .filter(|id| id != chat)
        .collect();
    let mut rows = body().push(
        widget::search_input(
            model.tr("Search contacts"),
            app.send_contact_search.as_str(),
        )
        .id(Id::new("send-contact-search"))
        .on_input(|value| {
            edit("search contacts to send", move |model| {
                model.app.send_contact_search.clone_from(&value)
            })
        }),
    );
    if contacts.is_empty() {
        rows = rows.push(look::hint(model.tr("No matching contacts")));
    }
    for id in contacts {
        rows = rows.push(person(
            model,
            &id,
            app.display_name(&id),
            cosmiczap_core::model::phone_of(&id).map(cosmiczap_core::util::phone),
            Some(Action::PickContact(id.clone()).into()),
        ));
    }
    surface(model, model.tr("Send contact"), rows, "Close")
}

pub(super) fn new_group(model: &Model) -> Element<'_> {
    let app = &model.app;
    let Some(draft) = &app.new_group else {
        return surface(model, model.tr("Add members"), body(), "Close");
    };
    if draft.stage == Stage::Naming {
        let create = draft
            .can_create()
            .then_some(Message::Do(Action::CreateGroup));
        let mut field = widget::text_input(model.tr("Group name (required)"), draft.name.as_str())
            .id(Id::new("new-group-name"));
        if !draft.creating {
            field = field
                .on_input(|value| {
                    edit("group name", move |model| {
                        if let Some(draft) = &mut model.app.new_group {
                            draft.name = value
                                .chars()
                                .take(cosmiczap_core::model::GROUP_NAME_LIMIT)
                                .collect();
                        }
                    })
                })
                .on_submit_maybe(create.clone().map(|message| move |_| message.clone()));
        }
        let mut rows = body()
            .push(look::avatar(
                draft.picture.as_deref(),
                draft.subject(),
                72.0,
            ))
            .push(
                widget::button::standard(model.tr(if draft.picture.is_some() {
                    "Change photo"
                } else {
                    "Add group photo"
                }))
                .on_press_maybe((!draft.creating).then_some(Action::PickNewGroupPicture.into())),
            );
        if draft.picture.is_some() {
            rows = rows.push(
                widget::button::standard(model.tr("Remove photo")).on_press_maybe(
                    (!draft.creating).then_some(Action::RemoveNewGroupPicture.into()),
                ),
            );
        }
        let members = draft.members.len();
        rows = rows
            .push(field)
            .push(look::hint(format!(
                "{}/{}",
                draft.name.chars().count(),
                cosmiczap_core::model::GROUP_NAME_LIMIT
            )))
            .push(look::hint(
                cosmiczap_core::i18n::ngettext(
                    app.locale,
                    "{count} member besides you",
                    "{count} members besides you",
                    members as u32,
                )
                .replace("{count}", &members.to_string()),
            ))
            .push(widget::text::body(
                draft
                    .members
                    .iter()
                    .map(|id| app.display_name(id))
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        if draft.creating {
            rows = rows.push(super::super::login::busy(model.tr("Creating the group…")));
        } else {
            if create.is_none() {
                rows = rows.push(look::hint(model.tr("Enter a name for the group.")));
            }
            rows = rows.push(button(model, "Back", Action::NewGroupBack));
        }
        return action_dialog(model, "New group", rows, "Create", create);
    }

    let adding = draft.adding.is_some();
    let mut rows = body().push(chat_search(model));
    for id in &draft.members {
        rows = rows.push(person(
            model,
            id,
            app.display_name(id),
            None,
            (!draft.creating).then(|| Action::ToggleNewGroupMember(id.clone()).into()),
        ));
    }
    let contacts: Vec<_> = contact_choices(app, &search_key(app.new_chat_search.trim()))
        .into_iter()
        .filter(|id| draft.offers(id))
        .collect();
    if contacts.is_empty() {
        rows = rows.push(look::hint(model.tr("No matching contacts")));
    }
    for id in contacts {
        rows = rows.push(
            widget::toggler(draft.picked(&id))
                .label(app.display_name(&id))
                .width(Length::Fill)
                .on_toggle_maybe(
                    (!draft.creating)
                        .then_some(move |_| Action::ToggleNewGroupMember(id.clone()).into()),
                ),
        );
    }
    let selected = draft.members.len();
    rows = rows.push(look::hint(
        cosmiczap_core::i18n::ngettext(
            app.locale,
            "{count} selected",
            "{count} selected",
            selected as u32,
        )
        .replace("{count}", &selected.to_string()),
    ));
    let ready = if adding {
        draft.can_add()
    } else {
        draft.can_advance()
    };
    if selected == 0 {
        rows = rows.push(look::hint(model.tr("Choose at least one person")));
    }
    let label = if adding {
        cosmiczap_core::i18n::pgettext(app.locale, "add group members", "Add").into_owned()
    } else {
        model.tr("Next")
    };
    rows = rows.push(
        widget::button::suggested(label).on_press_maybe(ready.then_some(if adding {
            Action::AddGroupMembers.into()
        } else {
            Action::NewGroupNext.into()
        })),
    );
    surface(
        model,
        model.tr(if adding {
            "Add members"
        } else {
            "Add group members"
        }),
        rows,
        "Close",
    )
}

pub(super) fn blocked_name(model: &Model, chat: &str) -> String {
    if model.app.chat(chat).is_some_and(|chat| chat.locked) && !model.app.locked_folder_open() {
        model.tr("Locked chat")
    } else {
        model.app.chat_title_of(chat)
    }
}

pub(super) fn blocked(model: &Model) -> Element<'_> {
    let app = &model.app;
    let mut rows = body();
    if app.blocklist.loading || app.blocklist.pending {
        rows = rows.push(look::symbol("emblem-synchronizing-symbolic", 16));
    }
    if !app.is_connected() {
        rows = rows.push(look::hint(
            model.tr("Connect to WhatsApp to block or unblock contacts."),
        ));
    }
    if app.blocklist.failed {
        rows = rows
            .push(widget::text::body(
                model.tr("Could not load blocked contacts."),
            ))
            .push(
                widget::button::standard(model.tr("Try again"))
                    .on_press_maybe(app.is_connected().then_some(Action::FetchBlocklist.into())),
            );
    }
    let mut ids: Vec<_> = app.blocklist.ids.iter().flatten().collect();
    ids.sort_by_cached_key(|id| search_key(&blocked_name(model, id)));
    if ids.is_empty() && app.blocklist.ids.is_some() {
        rows = rows.push(look::hint(model.tr("No blocked contacts")));
    }
    for id in ids {
        rows = rows.push(
            widget::row::with_children(vec![
                widget::text::body(blocked_name(model, id))
                    .width(Length::Fill)
                    .into(),
                widget::button::standard(model.tr("Unblock"))
                    .on_press_maybe((app.is_connected() && app.blocklist.editable()).then(|| {
                        Action::ShowDialog(Dialog::ConfirmBlock {
                            chat: id.clone(),
                            blocked: false,
                            from_list: true,
                        })
                        .into()
                    }))
                    .into(),
            ])
            .align_y(Alignment::Center),
        );
    }
    surface(model, model.tr("Blocked contacts"), rows, "Close")
}

pub(super) fn join_group(model: &Model) -> Element<'_> {
    let mut rows = body();
    let mut title = "Group invite";
    let mut submit = None;
    let mut cancel = "Close";
    match model.app.invite.as_ref().map(|invite| &invite.state) {
        Some(InviteState::Loading) => {
            rows = rows.push(super::super::login::busy(model.tr("Looking up the group…")))
        }
        Some(InviteState::Failed(error)) => rows = rows.push(widget::text::body(error.as_str())),
        Some(state @ (InviteState::Ready(info) | InviteState::Joining(info))) => {
            title = "Join group";
            cancel = "Cancel";
            rows = rows.push(widget::text::heading(info.subject.as_str()));
            if let Some(count) = info.members {
                rows = rows.push(look::hint(
                    cosmiczap_core::i18n::ngettext(
                        model.app.locale,
                        "{} member",
                        "{} members",
                        count as u32,
                    )
                    .replace("{}", &count.to_string()),
                ));
            }
            if let Some(description) = &info.description {
                rows = rows.push(widget::text::body(description.as_str()));
            }
            let member = model.app.chat(&info.id).is_some_and(|chat| !chat.left);
            if info.approval && !member {
                rows = rows.push(look::hint(
                    model.tr("An admin must approve your request before you join."),
                ));
            }
            let joining = matches!(state, InviteState::Joining(_));
            submit = Some(
                widget::button::suggested(model.tr(match (joining, member, info.approval) {
                    (true, _, _) => "Joining…",
                    (false, true, _) => "Open chat",
                    (false, false, true) => "Request to join",
                    _ => "Join group",
                }))
                .on_press_maybe((!joining).then_some(Action::JoinGroup.into())),
            );
        }
        None => {}
    }
    surface(model, model.tr(title), rows.push_maybe(submit), cancel)
}

pub(super) fn forward<'a>(model: &'a Model, messages: &[String]) -> Element<'a> {
    let app = &model.app;
    let title = if messages.len() == 1 {
        model.tr("Forward message")
    } else {
        cosmiczap_core::i18n::ngettext(
            app.locale,
            "Forward {count} message",
            "Forward {count} messages",
            messages.len() as u32,
        )
        .replace("{count}", &messages.len().to_string())
    };
    let mut rows = body();
    if app.forward_reviewing {
        rows = rows.push(widget::text::heading(model.tr("Forward to these chats?")));
        for id in &app.forward_recipients {
            rows = rows.push(widget::text::body(app.chat_title_of(id)));
        }
        rows = rows
            .push(button(model, "Back", Action::BackToForwardSelection))
            .push(button(model, "Forward", Action::ConfirmForward));
    } else {
        rows = rows.push(
            widget::search_input(model.tr("Search chats"), app.forward_search.as_str())
                .id(Id::new("forward-search"))
                .on_input(|value| {
                    edit("forward search", move |model| {
                        model.app.forward_search.clone_from(&value)
                    })
                }),
        );
        let needle = search_key(app.forward_search.trim());
        let mut chats: Vec<_> = app
            .chats
            .iter()
            .filter(|chat| forwardable(chat) && !app.blocklist.contains(&chat.id))
            .filter_map(|chat| {
                let title = app.chat_title(chat);
                (needle.is_empty()
                    || app.text_matches(&title, &needle)
                    || chat.phone().is_some_and(|phone| phone.contains(&needle)))
                .then_some((chat, title))
            })
            .collect();
        chats.sort_by_key(|(chat, _)| std::cmp::Reverse(chat.last_activity));
        let selected = app.forward_recipients.len();
        let full = app.forward_limit > 1 && selected >= app.forward_limit;
        let limit = if app.forward_limit == 1 {
            model.tr("Messages forwarded many times can be sent to one chat at a time")
        } else {
            cosmiczap_core::i18n::ngettext(
                app.locale,
                "You can forward to up to {count} chat",
                "You can forward to up to {count} chats",
                app.forward_limit as u32,
            )
            .replace("{count}", &app.forward_limit.to_string())
        };
        rows = rows.push(look::hint(limit));
        if selected > 0 {
            rows = rows.push(look::hint(
                cosmiczap_core::i18n::ngettext(
                    app.locale,
                    "{count} recipient selected",
                    "{count} recipients selected",
                    selected as u32,
                )
                .replace("{count}", &selected.to_string()),
            ));
        }
        rows = rows.push(
            widget::button::suggested(model.tr(if selected > 1 {
                "Review recipients"
            } else {
                "Forward"
            }))
            .on_press_maybe((selected > 0).then_some(if selected > 1 {
                Action::ReviewForward.into()
            } else {
                Action::ConfirmForward.into()
            })),
        );
        if chats.is_empty() {
            rows = rows.push(look::hint(model.tr("No writable chats found")));
        }
        for (chat, title) in chats {
            let picked = app.forward_recipients.contains(&chat.id);
            let id = chat.id.clone();
            rows = rows.push(
                widget::toggler(picked)
                    .label(title)
                    .width(Length::Fill)
                    .on_toggle_maybe(
                        (picked || !full)
                            .then_some(move |_| Action::ToggleForwardRecipient(id.clone()).into()),
                    ),
            );
        }
    }
    if messages.len() > 1 {
        rows = rows.push(look::hint(count(model, messages.len())));
    }
    surface(model, title, rows, "Close")
}

pub(super) fn labels(model: &Model) -> Element<'_> {
    let app = &model.app;
    let mut rows = body().push(widget::text::body(model.tr(
        "Labels stay on this computer. They do not reach your phone or anyone you chat with.",
    )));
    if app.labels.len() >= cosmiczap_core::archive::LABEL_LIMIT {
        rows = rows.push(look::hint(
            model
                .tr("You have {limit} labels, the most CosmicZap keeps.")
                .replace("{limit}", &cosmiczap_core::archive::LABEL_LIMIT.to_string()),
        ));
    } else {
        let name = app.label_name.trim();
        let create = (!name.is_empty()).then(|| {
            Message::Do(Action::CreateLabel {
                name: name.to_owned(),
                color_hex: app.label_color.clone(),
            })
        });
        rows = rows
            .push(
                widget::text_input(model.tr("New label"), app.label_name.as_str())
                    .id(Id::new("new-label-name"))
                    .on_input(|value| {
                        edit("label name", move |model| {
                            model.app.label_name = value
                                .chars()
                                .take(cosmiczap_core::archive::NAME_LIMIT)
                                .collect();
                        })
                    })
                    .on_submit_maybe(create.clone().map(|message| move |_| message.clone())),
            )
            .push(colors(model, &app.label_color, |value| {
                edit("label colour", move |model| {
                    model.app.label_color.clone_from(&value)
                })
            }))
            .push(widget::button::suggested(model.tr("Create")).on_press_maybe(create));
    }
    if app.labels.is_empty() {
        rows = rows.push(look::hint(model.tr(
            "No labels yet. Create one above, then add chats to it from their right-click menu.",
        )));
    }
    for label in &app.labels {
        let id = label.id.clone();
        let chats = app
            .chats
            .iter()
            .filter(|chat| app.chat_wears(chat, &id))
            .count();
        let details =
            cosmiczap_core::i18n::ngettext(app.locale, "{} chat", "{} chats", chats as u32)
                .replace("{}", &chats.to_string());
        rows = rows
            .push(widget::divider::horizontal::light())
            .push(widget::text::heading(label.name.as_str()))
            .push(look::hint(details));
        if let Some((_, name)) = app
            .label_editing
            .as_ref()
            .filter(|(editing, _)| editing == &id)
        {
            let color = model
                .values
                .get("label-edit-color")
                .unwrap_or(&label.color_hex);
            let save = (!name.trim().is_empty()).then(|| {
                let action = Action::UpdateLabel {
                    id: id.clone(),
                    name: name.trim().to_owned(),
                    color_hex: color.clone(),
                };
                edit("save label", move |model| {
                    model.app.label_editing = None;
                    model.values.remove("label-edit-color");
                    model.app.actions.push(action.clone());
                })
            });
            rows = rows
                .push(
                    widget::text_input(model.tr("New label"), name.as_str())
                        .id(Id::new("label-rename"))
                        .on_input(|value| {
                            edit("rename label", move |model| {
                                if let Some((_, name)) = &mut model.app.label_editing {
                                    *name = value
                                        .chars()
                                        .take(cosmiczap_core::archive::NAME_LIMIT)
                                        .collect();
                                }
                            })
                        })
                        .on_submit_maybe(save.clone().map(|message| move |_| message.clone())),
                )
                .push(colors(model, color, |value| {
                    edit("recolour label", move |model| {
                        model.values.insert("label-edit-color", value.clone());
                    })
                }))
                .push(widget::button::suggested(model.tr("Save")).on_press_maybe(save))
                .push(button(
                    model,
                    "Cancel",
                    edit("cancel label edit", |model| {
                        model.app.label_editing = None;
                        model.values.remove("label-edit-color");
                    }),
                ));
        } else {
            let draft = (id.clone(), label.name.clone());
            rows = rows.push(button(
                model,
                "Rename or recolour",
                edit("edit label", move |model| {
                    model.values.remove("label-edit-color");
                    model.app.label_editing = Some(draft.clone());
                }),
            ));
        }
        rows = rows.push(button(
            model,
            "Delete this label. Its chats keep their messages.",
            Action::DeleteLabel(id),
        ));
    }
    surface(model, model.tr("Labels"), rows, "Close")
}

fn colors(
    model: &Model,
    current: &str,
    change: impl Fn(String) -> Message + Send + Sync + 'static,
) -> Element<'static> {
    let options: Vec<_> = cosmiczap_core::ui::labels::PRESET_COLORS
        .into_iter()
        .map(|hex| {
            (
                hex,
                cosmiczap_core::ui::labels::color_name(model.app.locale, hex).into_owned(),
            )
        })
        .collect();
    let selected = options
        .iter()
        .position(|(hex, _)| hex.eq_ignore_ascii_case(current));
    let labels: Vec<_> = options.iter().map(|(_, name)| name.clone()).collect();
    widget::dropdown(labels, selected, move |index| {
        options
            .get(index)
            .map_or(Message::None, |(hex, _)| change((*hex).to_owned()))
    })
    .into()
}
