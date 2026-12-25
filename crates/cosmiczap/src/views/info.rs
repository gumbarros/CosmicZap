//! Chat and participant details, with separate pages for larger lists.

use crate::look::Clears as _;
use cosmic::{iced::Length, widget as w};
use cosmiczap_core::{
    group_admin::{LinkState, MemberChange, Permission, Roles},
    model::{Action, Chat, Dialog, InfoView, MediaTab},
    util,
};

use crate::{
    look, menu,
    model::{Element, Message, Model, edit, toggle},
};

type Column<'a> = w::Column<'a, Message, cosmic::Theme, cosmic::Renderer>;

fn button(
    model: &Model,
    label: &'static str,
    action: Action,
) -> w::button::TextButton<'static, Message> {
    w::button::standard(model.tr(label)).on_press(action.into())
}

/// One thing to do in the pane: a row with an icon, as wide as the pane.
fn act<'a>(icon: &'static str, label: String, press: Option<Message>) -> Element<'a> {
    w::button::custom(
        w::row::with_children(vec![
            look::symbol(icon, 16),
            w::text::body(label.clone()).width(Length::Fill).into(),
        ])
        .spacing(12)
        .align_y(cosmic::iced::Alignment::Center),
    )
    .class(look::row_class())
    .padding([8, 12])
    .width(Length::Fill)
    .name(label)
    .on_press_maybe(press)
    .into()
}

fn batch(actions: impl IntoIterator<Item = Action>) -> Message {
    Message::Batch(actions.into_iter().map(Message::Do).collect())
}

pub fn view(model: &Model) -> Element<'_> {
    let Some(panel) = &model.app.info else {
        return w::space().into();
    };
    let app = &model.app;
    let known = app.chat(&panel.chat);
    let fallback = Chat::new(panel.chat.clone(), app.display_name(&panel.chat));
    let chat = known.unwrap_or(&fallback);
    let page = match panel.view {
        InfoView::Media(_) if !app.info_media_allowed() => InfoView::Overview,
        InfoView::Members if !chat.is_group() => InfoView::Overview,
        InfoView::Permissions if !chat.can_manage_group() => InfoView::Overview,
        page => page,
    };
    let (title, content) = match page {
        InfoView::Overview => (
            if app.is_community_announcements(chat) {
                "Community info"
            } else if chat.is_group() {
                "Group info"
            } else if chat.is_channel() {
                "Channel info"
            } else {
                "Contact info"
            },
            overview(model, chat, known.is_some()).into(),
        ),
        InfoView::Members => ("Members", members(model, chat, true).into()),
        InfoView::Permissions => ("Group permissions", permissions(model, chat).into()),
        InfoView::Media(tab) => (
            "Media, links and docs",
            media(model, chat, Some(tab)).into(),
        ),
    };
    let back = page != InfoView::Overview || model.size.width < 1020.0;
    pane(
        model,
        title,
        if back { "Back" } else { "Close" },
        if back {
            "go-previous-symbolic"
        } else {
            "window-close-symbolic"
        },
        if page == InfoView::Overview {
            Action::CloseInfo
        } else {
            Action::ShowInfo(InfoView::Overview)
        },
        content,
    )
}

fn pane<'a>(
    model: &Model,
    title: &'static str,
    label: &'static str,
    icon: &'static str,
    close: Action,
    content: Element<'a>,
) -> Element<'a> {
    let spacing = cosmic::theme::spacing();
    w::column::with_capacity(3)
        .spacing(spacing.space_xs)
        .padding(spacing.space_s)
        .push(
            w::row::with_capacity(2)
                .align_y(cosmic::iced::Alignment::Center)
                .push(look::icon_button(icon, model.tr(label), Message::Do(close)))
                .push(w::text::heading(model.tr(title))),
        )
        .push(w::divider::horizontal::light())
        .push(
            w::scrollable(
                w::container(content)
                    .padding([0, 14, 0, 0])
                    .width(Length::Fill),
            )
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn overview<'a>(model: &'a Model, chat: &Chat, known: bool) -> Column<'a> {
    let app = &model.app;
    let id = &chat.id;
    let name = app.chat_title(chat);
    let mine = app.me.as_deref() == Some(id);
    let contact = chat.phone().is_some() && !mine;
    let saving = app.group_saving.contains(id);
    let editable = chat.can_edit_info() && !saving;
    let path = model.avatar_full(id).or_else(|| model.avatar(id));
    let view_photo = path.map(|path| Action::PreviewImage {
        path: path.to_owned(),
        chat: String::new(),
        message: String::new(),
        card: None,
    });
    let avatar = look::avatar(path, &name, 120.0);
    let photo: Element<'_> = if editable {
        let key = "info.photo";
        menu::button(
            model,
            key,
            w::button::custom(avatar)
                .class(cosmic::theme::Button::Transparent)
                .name(model.tr("Change group photo"))
                .on_press(toggle(key)),
            || {
                let mut items = Vec::new();
                if let Some(view) = view_photo {
                    items.push(menu::item(
                        model.tr("View photo"),
                        "image-x-generic-symbolic",
                        view,
                    ));
                }
                items.push(menu::item(
                    model.tr("Change photo"),
                    "document-edit-symbolic",
                    Action::PickGroupPicture(id.clone()),
                ));
                if path.is_some() {
                    items.push(menu::item(
                        model.tr("Remove photo"),
                        "edit-delete-symbolic",
                        Action::RemoveGroupPicture(id.clone()),
                    ));
                }
                items
            },
        )
    } else if let Some(action) = view_photo {
        w::button::custom(avatar)
            .class(cosmic::theme::Button::Transparent)
            .name(model.tr("View photo"))
            .on_press(action.into())
            .into()
    } else {
        avatar
    };
    let mut column = w::column::with_capacity(16)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(w::container(photo).center_x(Length::Fill));
    if contact && let Some((first, last)) = &app.contact_edit {
        let save = (!(first.trim().is_empty() && last.trim().is_empty())).then(|| {
            Message::Do(Action::SaveContact {
                id: id.clone(),
                first: first.trim().to_owned(),
                last: last.trim().to_owned(),
            })
        });
        let mut first = w::text_input(model.tr("First name"), first).on_input(|value| {
            edit("contact first name", move |model| {
                if let Some((first, _)) = &mut model.app.contact_edit {
                    first.clone_from(&value);
                }
            })
        });
        let mut last = w::text_input(model.tr("Surname"), last).on_input(|value| {
            edit("contact surname", move |model| {
                if let Some((_, last)) = &mut model.app.contact_edit {
                    last.clone_from(&value);
                }
            })
        });
        if let Some(save) = &save {
            first = first.on_submit({
                let save = save.clone();
                move |_| save.clone()
            });
            last = last.on_submit({
                let save = save.clone();
                move |_| save.clone()
            });
        }
        column = column
            .push(first)
            .push(last)
            .push(w::button::suggested(model.tr("Save name (Enter)")).on_press_maybe(save))
            .push(button(model, "Cancel", Action::CloseContactEdit));
    } else {
        column = column.push(w::container(w::text::title3(name.clone())).center_x(Length::Fill));
        if editable {
            column = column.push(group_field(model, chat, false));
        }
    }
    if let Some(phone) = chat.phone() {
        column = column.push(look::hint(util::phone(phone)));
    }
    if saving {
        column = column.push(look::hint(model.tr("Saving…")));
    }
    let count = chat.participants.len();
    if chat.is_group() && count > 0 {
        column = column.push(look::hint(
            cosmiczap_core::i18n::ngettext(app.locale, "{} member", "{} members", count as u32)
                .replace("{}", &count.to_string()),
        ));
    }
    if let Some(presence) = app.presence.get(id) {
        if presence.online {
            column = column.push(look::hint(model.tr("online")));
        } else if let Some(seen) = presence.last_seen {
            column = column.push(look::hint(util::last_seen(app.locale, seen)));
        }
    }
    if let Some(until) = chat.muted_until {
        column = column.push(look::hint(if until == 0 {
            model.tr("Muted")
        } else {
            model
                .tr("Muted until {}")
                .replace("{}", &util::chat_stamp(app.locale, until))
        }));
    }
    column = column.push(actions(model, chat, name, known, mine, contact));
    if known && !chat.is_channel() && !chat.left {
        let changeable =
            (!chat.is_group() || chat.can_edit_info()) && !app.timer_saving.contains(id);
        let timer = util::disappearing_line(app.locale, chat.ephemeral_expiration);
        if changeable || timer.is_some() {
            let key = "info.timer";
            let trigger = act(
                "alarm-symbolic",
                timer.unwrap_or_else(|| model.tr("Disappearing messages")),
                changeable.then(|| toggle(key)),
            );
            column = column.push(menu::button(model, key, trigger, || {
                [
                    (0, "Off"),
                    (86_400, "24 hours"),
                    (604_800, "7 days"),
                    (7_776_000, "90 days"),
                ]
                .into_iter()
                .map(|(seconds, label)| {
                    menu::choice(
                        model.tr(label),
                        chat.ephemeral_expiration == Some(seconds),
                        Message::Batch(vec![
                            toggle(key),
                            Action::SetDisappearingTimer {
                                chat: id.clone(),
                                seconds,
                            }
                            .into(),
                        ]),
                    )
                })
                .collect()
            }));
        }
        if app.timer_saving.contains(id) {
            column = column.push(look::hint(model.tr("Saving…")));
        }
    }
    if chat.is_group() {
        column = column.push(group_field(model, chat, true));
    }
    if app.info_media_allowed() {
        column = column.push(media(model, chat, None));
    }
    if !chat.is_group() && !chat.is_channel() && !app.our_ids().contains(&id.as_str()) {
        column = column.push(common_groups(model, id));
    }
    if chat.can_manage_group() {
        column = column.push(act(
            "system-users-symbolic",
            model.tr("Group permissions"),
            Some(Action::ShowInfo(InfoView::Permissions).into()),
        ));
    }
    if chat.is_group() && count > 0 {
        column = column.push(members(model, chat, false));
    }
    if chat.can_leave(&app.our_ids()) {
        column = column.push(
            w::button::destructive(model.tr(if chat.is_channel() {
                "Leave channel"
            } else {
                "Leave group"
            }))
            .on_press(Action::ShowDialog(Dialog::ConfirmLeaveGroup(id.clone())).into()),
        );
    }
    column
}

fn actions<'a>(
    model: &Model,
    chat: &Chat,
    name: String,
    known: bool,
    mine: bool,
    contact: bool,
) -> Element<'a> {
    let id = &chat.id;
    let app = &model.app;
    let mut rows = Vec::new();
    if !chat.is_group() && !mine {
        rows.push(act(
            "mail-message-new-symbolic",
            model.tr("Message"),
            Some(batch([
                Action::StartChat {
                    id: id.clone(),
                    name: name.clone(),
                    dismiss_dialog: false,
                },
                Action::CloseInfo,
            ])),
        ));
    }
    if contact {
        let known = app
            .contacts
            .get(id)
            .and_then(|c| c.full_name.as_deref())
            .is_some_and(|name| !name.is_empty());
        rows.push(act(
            "document-edit-symbolic",
            model.tr(if known { "Rename" } else { "Add to contacts" }),
            Some(
                Action::EditContact {
                    id: id.clone(),
                    name: name.trim_start_matches('~').to_owned(),
                }
                .into(),
            ),
        ));
    }
    if let Some(phone) = chat.phone() {
        rows.push(act(
            "edit-copy-symbolic",
            model.tr("Copy number"),
            Some(Action::CopyText(format!("+{phone}")).into()),
        ));
    }
    if known {
        let muted = chat.muted(util::now());
        rows.push(act(
            if muted {
                "audio-volume-high-symbolic"
            } else {
                "audio-volume-muted-symbolic"
            },
            model.tr(if muted { "Unmute" } else { "Mute" }),
            Some(Action::SetMuted(id.clone(), (!muted).then_some(0)).into()),
        ));
        rows.push(act(
            "pin-symbolic",
            model.tr(if chat.pinned { "Unpin" } else { "Pin" }),
            Some(Action::SetPinned(id.clone(), !chat.pinned).into()),
        ));
        rows.push(act(
            "folder-symbolic",
            model.tr(if chat.archived {
                "Unarchive"
            } else {
                "Archive"
            }),
            Some(batch([
                Action::SetArchived(id.clone(), !chat.archived),
                Action::CloseInfo,
            ])),
        ));
    }
    if cosmiczap_core::blocking::eligible(id, app.me.as_deref(), app.me_lid.as_deref()) {
        rows.push(act(
            "action-unavailable-symbolic",
            cosmiczap_core::ui::blocking::label(app, id).into_owned(),
            (app.is_connected() && app.blocklist.editable()).then(|| {
                Action::ShowDialog(Dialog::ConfirmBlock {
                    chat: id.clone(),
                    blocked: !app.blocklist.contains(id),
                    from_list: false,
                })
                .into()
            }),
        ));
    }
    w::column::with_children(rows).into()
}

fn group_field<'a>(model: &'a Model, chat: &Chat, description: bool) -> Element<'a> {
    let app = &model.app;
    let editable = chat.can_edit_info() && !app.group_saving.contains(&chat.id);
    let (draft, hint, apply, cancel) = if description {
        (
            &app.group_description_edit,
            "Group description",
            "Save description",
            Action::CloseGroupDescription,
        )
    } else {
        (
            &app.group_name_edit,
            "Group name",
            "Save name (Enter)",
            Action::CloseGroupName,
        )
    };
    if editable && let Some(draft) = draft {
        let chat_id = chat.id.clone();
        let action = if description {
            Action::SetGroupDescription {
                chat: chat_id,
                description: draft.trim().to_owned(),
            }
        } else if draft.trim().is_empty() || draft.trim() == chat.name {
            Action::CloseGroupName
        } else {
            Action::SetGroupName {
                chat: chat_id,
                name: draft.trim().to_owned(),
            }
        };
        return w::column::with_capacity(3)
            .push(
                w::text_input(model.tr(hint), draft)
                    .on_input(move |value| {
                        edit("group information", move |model| {
                            let field = if description {
                                &mut model.app.group_description_edit
                            } else {
                                &mut model.app.group_name_edit
                            };
                            if let Some(draft) = field {
                                draft.clone_from(&value);
                            }
                        })
                    })
                    .on_submit({
                        let action = action.clone();
                        move |_| action.clone().into()
                    }),
            )
            .push(button(model, apply, action))
            .push(button(
                model,
                if description {
                    "Cancel"
                } else {
                    "Cancel (Escape)"
                },
                cancel,
            ))
            .into();
    }
    let mut column = w::column::with_capacity(2);
    let text = chat
        .group_description
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    if description && let Some(text) = text {
        column = column.push(w::text::body(text.to_owned()));
    }
    if editable {
        let (label, action) = if description {
            (
                if text.is_some() {
                    "Edit group description"
                } else {
                    "Add group description"
                },
                Action::EditGroupDescription(text.unwrap_or_default().to_owned()),
            )
        } else {
            (
                "Edit group name",
                Action::EditGroupName(if chat.group_subject_known {
                    chat.name.clone()
                } else {
                    String::new()
                }),
            )
        };
        column = column.push(button(model, label, action));
    }
    column.into()
}

fn members<'a>(model: &'a Model, chat: &Chat, all: bool) -> Column<'a> {
    let app = &model.app;
    let rows = app.participant_list(chat);
    let roles = Roles::of(chat);
    let ours = app.our_ids();
    let mut column = w::column::with_capacity(12).spacing(cosmic::theme::spacing().space_xxs);
    if all {
        column = column.push(
            w::search_input(model.tr("Search name or number"), &app.info_member_search)
                .on_input(|value| {
                    edit("search group members", move |model| {
                        model.app.info_member_search.clone_from(&value);
                    })
                })
                .clears(
                    &app.info_member_search,
                    edit("clear member search", |model| {
                        model.app.info_member_search.clear()
                    }),
                ),
        );
    } else {
        column = column.push(w::text::heading(
            model
                .tr("Members ({})")
                .replace("{}", &rows.len().to_string()),
        ));
        if chat.can_add_members() {
            column = column.push(button(
                model,
                "Add members",
                Action::ShowDialog(Dialog::AddGroupMembers(chat.id.clone())),
            ));
        }
        if chat.can_share_invite_link() {
            column = column.push(invite(model, chat));
        }
    }
    let query = if all {
        app.info_member_search.trim()
    } else {
        ""
    };
    let needle = util::search_key(query);
    let digits = query
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>();
    let visible = rows
        .iter()
        .filter(|(id, name)| {
            util::search_matches(&util::search_key(name), &needle)
                || (!digits.is_empty()
                    && cosmiczap_core::model::phone_of(id)
                        .is_some_and(|phone| phone.contains(&digits)))
        })
        .collect::<Vec<_>>();
    let limit = if all { limit(model, "info.members") } else { 5 };
    for (member, name) in visible.iter().take(limit).copied() {
        let row = w::row::with_capacity(3)
            .align_y(cosmic::iced::Alignment::Center)
            .push(look::avatar(model.avatar(member), name, 28.0))
            .push(w::text::body(name.clone()).width(Length::Fill));
        let row = if roles.is_admin(member) {
            row.push(look::hint(model.tr("Group admin")))
        } else {
            row
        };
        let target = w::button::custom(row.spacing(10))
            .class(look::row_class())
            .width(Length::Fill)
            .on_press(Action::OpenInfo(member.clone()).into());
        let items = || {
            roles
                .changes(member, &ours)
                .into_iter()
                .map(|change| {
                    let (label, action) = match change {
                        MemberChange::Remove => (
                            "Remove from group",
                            Action::ShowDialog(Dialog::ConfirmRemoveMember {
                                chat: chat.id.clone(),
                                member: member.clone(),
                            }),
                        ),
                        _ => (
                            if change == MemberChange::Promote {
                                "Make group admin"
                            } else {
                                "Dismiss as admin"
                            },
                            Action::ChangeGroupMember {
                                chat: chat.id.clone(),
                                member: member.clone(),
                                change,
                            },
                        ),
                    };
                    menu::item(model.tr(label), "system-users-symbolic", action)
                })
                .collect::<Vec<_>>()
        };
        let mut row = w::row::with_capacity(2).push(menu::context(target, items()));
        if !roles.changes(member, &ours).is_empty() {
            let key = format!("info.member.{member}");
            row = row.push(menu::button(
                model,
                &key,
                look::icon_button(
                    "view-more-symbolic",
                    model.tr("Options for {name}").replace("{name}", name),
                    toggle(key.clone()),
                ),
                items,
            ));
        }
        column = column.push(row);
    }
    if visible.is_empty() && all {
        column = column.push(look::hint(model.tr("No matching contacts")));
    }
    if visible.len() > limit {
        column = if all {
            column.push(more(model, "info.members"))
        } else {
            column.push(
                w::button::standard(
                    model
                        .tr("View all ({} more)")
                        .replace("{}", &(visible.len() - limit).to_string()),
                )
                .on_press(Action::ShowInfo(InfoView::Members).into()),
            )
        };
    }
    column
}

fn invite<'a>(model: &Model, chat: &Chat) -> Element<'a> {
    let state = model
        .app
        .info_invite
        .as_ref()
        .filter(|(id, _)| id == &chat.id)
        .map(|(_, state)| state);
    if state.is_none() {
        model.ask(Action::FetchInviteLink(chat.id.clone()));
    }
    let mut section =
        w::column::with_capacity(4).push(w::text::heading(model.tr("Invite via link")));
    section =
        match state {
            Some(LinkState::Known(link)) => section
                .push(w::text::body(link.as_str().to_owned()))
                .push(button(
                    model,
                    "Copy link",
                    Action::CopyInviteLink(chat.id.clone()),
                )),
            Some(LinkState::Failed(failure)) => section
                .push(look::hint(failure.link_message(model.app.locale)))
                .push(button(
                    model,
                    "Try again",
                    Action::FetchInviteLink(chat.id.clone()),
                )),
            _ => section.push(look::hint(model.tr("Getting the link…"))),
        };
    if chat.can_manage_group() {
        section = section.push(w::button::standard(model.tr("Reset link")).on_press_maybe(
            (state.is_some() && !matches!(state, Some(LinkState::Loading))).then(|| {
                Action::ShowDialog(Dialog::ConfirmResetInviteLink(chat.id.clone())).into()
            }),
        ));
    }
    section.into()
}

fn permissions<'a>(model: &Model, chat: &Chat) -> Column<'a> {
    let mut column = w::column::with_capacity(8)
        .spacing(cosmic::theme::spacing().space_s)
        .push(w::text::heading(model.tr("Members can:")));
    let saving = model.app.group_saving.contains(&chat.id);
    for permission in Permission::ALL {
        if permission == Permission::ApproveMembers {
            column = column.push(w::text::heading(model.tr("Admins can:")));
        }
        let label = permission.label(model.app.locale);
        let value = permission.value(chat);
        let id = chat.id.clone();
        let control = w::toggler(value.unwrap_or_default())
            .label(label)
            .width(Length::Fill);
        let control = if !saving && value.is_some() {
            control.on_toggle(move |members| {
                Action::SetGroupPermission {
                    chat: id.clone(),
                    permission,
                    members,
                }
                .into()
            })
        } else {
            control
        };
        column = column
            .push(control)
            .push(look::hint(permission.description(model.app.locale)));
    }
    if saving {
        column = column.push(look::hint(model.tr("Saving…")));
    }
    column
}

fn common_groups<'a>(model: &'a Model, id: &str) -> Element<'a> {
    let groups = cosmiczap_core::ui::info::groups_in_common(&model.app, id);
    let mut column = w::column::with_capacity(groups.len().min(5) + 2);
    if !groups.is_empty() {
        column = column.push(w::text::heading(
            cosmiczap_core::i18n::ngettext(
                model.app.locale,
                "{} group in common",
                "{} groups in common",
                groups.len() as u32,
            )
            .replace("{}", &groups.len().to_string()),
        ));
        let count = if model.app.info_expanded.common_groups {
            groups.len()
        } else {
            3
        };
        let extra = groups.len().saturating_sub(count);
        for (id, name) in groups.into_iter().take(count) {
            let row = w::row::with_capacity(2)
                .spacing(10)
                .align_y(cosmic::iced::Alignment::Center)
                .push(look::avatar(model.avatar(&id), &name, 28.0))
                .push(w::text(name));
            column = column.push(
                w::button::custom(row)
                    .class(look::row_class())
                    .width(Length::Fill)
                    .on_press(batch([Action::OpenChat(id), Action::CloseInfo])),
            );
        }
        if extra > 0 {
            column = column.push(
                w::button::standard(
                    model
                        .tr("View all ({} more)")
                        .replace("{}", &extra.to_string()),
                )
                .on_press(edit("expand shared groups", |model| {
                    model.app.info_expanded.common_groups = true
                })),
            );
        }
    }
    column.into()
}

fn media<'a>(model: &'a Model, chat: &Chat, tab: Option<MediaTab>) -> Column<'a> {
    let mut column = w::column::with_capacity(12).spacing(cosmic::theme::spacing().space_xxs);
    let app = &model.app;
    let listing = app
        .info_media
        .as_ref()
        .filter(|media| media.chat == chat.id);
    let count = |tab| {
        listing.map_or(0, |media| match tab {
            MediaTab::Media => media.media.len(),
            MediaTab::Docs => media.docs.len(),
            MediaTab::Links => media.links.len(),
        })
    };
    if tab.is_none() {
        column = column.push(act(
            "image-x-generic-symbolic",
            model.tr("Media, links and docs"),
            Some(Action::ShowInfo(InfoView::Media(MediaTab::Media)).into()),
        ));
    } else {
        let tabs = [MediaTab::Media, MediaTab::Docs, MediaTab::Links]
            .into_iter()
            .map(|choice| {
                let label = cosmiczap_core::ui::info::tab_label(app, choice);
                w::button::custom(w::text::body(format!("{label} {}", count(choice))))
                    .padding(6)
                    .class(if Some(choice) == tab {
                        cosmic::theme::Button::Suggested
                    } else {
                        cosmic::theme::Button::Text
                    })
                    .on_press(Action::ShowInfo(InfoView::Media(choice)).into())
                    .into()
            })
            .collect::<Vec<_>>();
        column = column.push(w::row::with_children(tabs));
    }
    let Some(listing) = listing else {
        if app.info_media_failed {
            column = column
                .push(look::hint(model.tr("Could not list the media.")))
                .push(button(model, "Try again", Action::RetryInfoMedia));
        } else if app.info_media_pending {
            column = column.push(w::indeterminate_circular());
        }
        return column;
    };
    let selected = tab.unwrap_or(MediaTab::Media);
    let (truncated, title, hint) = match selected {
        MediaTab::Media => (
            listing.media_truncated,
            "No media",
            "Photos and videos shared in this chat will show here.",
        ),
        MediaTab::Docs => (
            listing.docs_truncated,
            "No documents",
            "Files shared in this chat will show here.",
        ),
        MediaTab::Links => (
            listing.links_truncated,
            "No links",
            "Links shared in this chat will show here.",
        ),
    };
    if tab.is_some() && truncated {
        column = column.push(look::hint(model.tr("Only the newest items are listed.")));
    }
    if tab.is_some() && count(selected) == 0 {
        return column.push(look::empty(
            "folder-symbolic",
            model.tr(title),
            model.tr(hint),
        ));
    }
    let max = if tab.is_some() {
        limit(model, "info.media")
    } else {
        4
    };
    let jump = |id: &str| {
        let action = Action::OpenMessage {
            chat: chat.id.clone(),
            message: id.to_owned(),
        };
        if model.size.width < 1020.0 {
            batch([action, Action::CloseInfo])
        } else {
            action.into()
        }
    };
    if selected == MediaTab::Links {
        for link in listing.links.iter().take(max) {
            column = column.push(
                w::button::custom(
                    w::column::with_capacity(2)
                        .push(w::text::body(link.url.clone()))
                        .push(look::hint(cosmiczap_core::ui::info::domain(&link.url))),
                )
                .class(look::row_class())
                .width(Length::Fill)
                .on_press(Action::OpenUrl(link.url.clone()).into()),
            );
        }
    } else {
        let rows = if selected == MediaTab::Docs {
            &listing.docs
        } else {
            &listing.media
        };
        for message in rows.iter().take(max) {
            let label = message.summary_in(app.locale);
            let row = w::row::with_capacity(2).align_y(cosmic::iced::Alignment::Center);
            let row = match message.thumbnail.as_deref() {
                Some(bytes) if selected == MediaTab::Media => {
                    row.push(w::image(look::picture(bytes)).width(52).height(52))
                }
                _ => row.push(look::symbol(
                    if selected == MediaTab::Docs {
                        "text-x-generic-symbolic"
                    } else {
                        "image-x-generic-symbolic"
                    },
                    24,
                )),
            };
            column = column.push(
                w::button::custom(
                    row.spacing(10).push(
                        w::column::with_capacity(2)
                            .push(w::text::body(label))
                            .push(look::hint(util::chat_stamp(app.locale, message.timestamp))),
                    ),
                )
                .class(look::row_class())
                .width(Length::Fill)
                .on_press(jump(&message.id)),
            );
        }
    }
    if tab.is_some() && count(selected) > max {
        column = column.push(more(model, "info.media"));
    }
    column
}

fn limit(model: &Model, key: &'static str) -> usize {
    model.value(key).parse().unwrap_or(48)
}

fn more(model: &Model, key: &'static str) -> w::button::TextButton<'static, Message> {
    w::button::standard(model.tr("Show more")).on_press(edit("show more info rows", move |model| {
        let next = limit(model, key) + 48;
        model.values.insert(key, next.to_string());
    }))
}

// The shared shell has no info settle hook yet. The view does not require
// per-frame updates.
