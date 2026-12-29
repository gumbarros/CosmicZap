//! Communities and their visible subgroups, using the account's membership state.

use cosmic::iced::{Alignment, Length};
use cosmic::{theme, widget};
use cosmiczap_core::i18n::ngettext;
use cosmiczap_core::model::{Action, Chat, CommunityInfo, CommunitySubgroup, Page};
use cosmiczap_core::{markup, util};

use crate::{
    look, menu,
    model::{Element, Message, Model, Task, edit, toggle},
};

const SEARCH: &str = "communities-search";
const SWITCHER: &str = "community-switcher";

fn chat<'a>(model: &'a Model, id: &str) -> Option<&'a Chat> {
    model.app.chat(id).filter(|chat| !chat.locked && !chat.left)
}

/// A joined chat can have a newer subject than the community snapshot.
fn subgroup_title(model: &Model, group: &CommunitySubgroup) -> String {
    if group.is_default_sub_group {
        return model.tr("Announcements");
    }
    chat(model, &group.id)
        .filter(|chat| {
            !chat.name.trim().is_empty() && (chat.group_subject_known || chat.name != "Group")
        })
        .map_or_else(|| group.name.clone(), |chat| chat.name.clone())
}

fn visible(model: &Model, group: &CommunitySubgroup) -> bool {
    !model.app.chat(&group.id).is_some_and(|chat| chat.locked)
        && (!group.is_hidden_group || chat(model, &group.id).is_some())
}

fn announcements<'a>(model: &Model, community: &'a CommunityInfo) -> Option<&'a CommunitySubgroup> {
    community
        .announcements()
        .filter(|group| !model.app.chat(&group.id).is_some_and(|chat| chat.locked))
}

fn count(model: &Model, group: bool, count: u32) -> String {
    let (one, many) = if group {
        ("{} group", "{} groups")
    } else {
        ("{} member", "{} members")
    };
    ngettext(model.app.locale, one, many, count).replace("{}", &count.to_string())
}

fn meta(model: &Model, community: &CommunityInfo, overview: bool) -> String {
    let groups = community
        .subgroups
        .iter()
        .filter(|group| visible(model, group))
        .count();
    let mut parts = Vec::with_capacity(3);
    if overview {
        parts.push(model.tr("Community"));
    }
    if groups > 0 || overview {
        parts.push(count(model, true, groups as u32));
    }
    if let Some(members) = community.participant_count {
        parts.push(count(model, false, members));
    }
    if parts.is_empty() {
        parts.push(model.tr("Community"));
    }
    parts.join(" · ")
}

pub(super) fn settle(model: &mut Model) -> Task {
    let app = &model.app;
    if app
        .current_chat()
        .and_then(|chat| app.community_of_chat(chat))
        .is_none()
    {
        model.open.remove(SWITCHER);
    }
    if model.app.page != Page::Communities || !model.app.focus_search {
        return Task::none();
    }
    model.app.focus_search = false;
    widget::text_input::focus(widget::Id::new(SEARCH))
}

pub fn list(model: &Model) -> Element<'_> {
    let spacing = theme::spacing();
    let header = widget::row::with_children(vec![
        widget::text::title3(model.tr("Communities"))
            .width(Length::Fill)
            .into(),
        look::icon_button(
            "view-refresh-symbolic",
            model.tr("Refresh communities"),
            Message::Do(Action::RefreshCommunities),
        ),
    ])
    .align_y(Alignment::Center);
    let search = widget::search_input(
        model.tr("Search communities or groups"),
        model.app.communities_search.as_str(),
    )
    .id(widget::Id::new(SEARCH))
    .on_input(|text| {
        edit("community search", move |model| {
            model.app.communities_search.clone_from(&text)
        })
    });
    widget::column::with_children(vec![header.into(), search.into(), results(model)])
        .height(Length::Fill)
        .spacing(spacing.space_xxs)
        .padding(spacing.space_xs)
        .into()
}

/// The chat header's button that lists the other groups of the community.
pub(super) fn switcher<'a>(model: &'a Model, community: &CommunityInfo) -> Element<'a> {
    let trigger = look::icon_button(
        "system-users-symbolic",
        model
            .tr("Community: {name}")
            .replace("{name}", &community.name),
        toggle(SWITCHER),
    );
    menu::button(model, SWITCHER, trigger, || {
        let close = |action| {
            Message::Batch(vec![
                Message::Do(action),
                edit("close community switcher", |model| {
                    model.open.remove(SWITCHER);
                }),
            ])
        };
        let mut items = vec![menu::Item::Folder(
            community.name.clone(),
            community
                .subgroups
                .iter()
                .filter(|group| visible(model, group))
                .map(|group| {
                    let title = subgroup_title(model, group);
                    let label = match chat(model, &group.id) {
                        None => format!("{title} ({})", model.tr("Join")),
                        Some(chat) if chat.unread > 0 => format!("{title} · {}", chat.unread),
                        Some(_) => title,
                    };
                    if model.app.joining_subgroups.contains(&group.id) {
                        menu::disabled(
                            format!("{label} · {}", model.tr("Joining…")),
                            "system-users-symbolic",
                        )
                    } else {
                        menu::choice(
                            label,
                            model.app.open_chat.as_deref() == Some(group.id.as_str()),
                            close(open_group(model, community, group)),
                        )
                    }
                })
                .collect(),
        )];
        items.push(menu::Item::Divider);
        items.push(menu::item(
            model.tr("View community"),
            "go-next-symbolic",
            close(Action::OpenCommunity(community.id.clone())),
        ));
        items
    })
}

fn results(model: &Model) -> Element<'_> {
    let app = &model.app;
    if app.communities.is_empty() {
        let (title, body) = if app.communities_loading {
            (
                "Loading communities",
                "Fetching your WhatsApp Communities and subgroups…",
            )
        } else {
            (
                "No communities yet",
                "Communities you participate in on WhatsApp appear here.",
            )
        };
        return look::empty("system-users-symbolic", model.tr(title), model.tr(body));
    }
    let needle = util::search_key(app.communities_search.trim());
    let mut items = widget::column::with_capacity(app.communities.len());
    let mut found = false;
    for community in &app.communities {
        let groups: Vec<_> = community
            .subgroups
            .iter()
            .filter(|group| visible(model, group))
            .collect();
        if !needle.is_empty()
            && !app.name_matches(&community.name, &needle)
            && !groups
                .iter()
                .any(|group| app.name_matches(&subgroup_title(model, group), &needle))
        {
            continue;
        }
        if found {
            items = items.push(widget::divider::horizontal::light());
        }
        found = true;
        let open = Action::OpenCommunity(community.id.clone());
        let selected = app.open_chat.is_none()
            && app.selected_community.as_deref() == Some(community.id.as_str());
        let unread = app.community_unread(community);
        let header = widget::row::with_children(vec![
            look::avatar(model.avatar(&community.id), &community.name, 40.0),
            widget::column::with_children(vec![
                widget::text::heading(&community.name).into(),
                look::hint(meta(model, community, false)).into(),
            ])
            .width(Length::Fill)
            .into(),
        ])
        .push_maybe((unread > 0).then(|| look::badge(unread as u32, false)))
        .push(look::symbol("go-next-symbolic", 16))
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs);
        items = items.push(row_button(header.into(), selected, Some(open.clone())));
        if let Some(group) = announcements(model, community) {
            items = items.push(subgroup(model, community, group));
        }
        let mut joined: Vec<_> = groups
            .iter()
            .filter_map(|group| {
                (!group.is_default_sub_group
                    && (needle.is_empty()
                        || app.name_matches(&subgroup_title(model, group), &needle)))
                .then(|| chat(model, &group.id).map(|chat| (*group, chat.last_activity)))
                .flatten()
            })
            .collect();
        joined.sort_by_key(|(_, stamp)| std::cmp::Reverse(*stamp));
        for (group, _) in joined.into_iter().take(3) {
            items = items.push(subgroup(model, community, group));
        }
        if !groups.is_empty() {
            items = items.push(
                widget::button::text(format!("{} ({})", model.tr("View all"), groups.len()))
                    .on_press(Message::Do(open)),
            );
        }
    }
    if !found {
        return look::empty(
            "system-search-symbolic",
            model.tr("No matching communities"),
            model.tr("Try another community or group name."),
        );
    }
    widget::scrollable(items).height(Length::Fill).into()
}

fn row_button(content: Element<'_>, selected: bool, action: Option<Action>) -> Element<'_> {
    widget::button::custom(content)
        .width(Length::Fill)
        .selected(selected)
        .class(look::row_class())
        .on_press_maybe(action.map(Message::Do))
        .into()
}

fn open_group(model: &Model, community: &CommunityInfo, group: &CommunitySubgroup) -> Action {
    if chat(model, &group.id).is_some() {
        Action::OpenChat(group.id.clone())
    } else {
        Action::JoinCommunitySubgroup {
            community: community.id.clone(),
            subgroup: group.id.clone(),
        }
    }
}

fn subgroup<'a>(
    model: &'a Model,
    community: &CommunityInfo,
    group: &'a CommunitySubgroup,
) -> Element<'a> {
    let chat = chat(model, &group.id);
    let title = subgroup_title(model, group);
    let picture = if group.is_default_sub_group {
        look::symbol("bullhorn-symbolic", 32)
    } else {
        look::avatar(model.avatar(&group.id), &title, 36.0)
    };
    let line = if let Some(chat) = chat {
        chat.last
            .as_ref()
            .map(|last| {
                let text = markup::plain(
                    &model
                        .app
                        .resolve_mention_tokens(&last.full_in(model.app.locale)),
                    &[],
                );
                cosmiczap_core::ui::chats::preview_words(model.app.locale, &text)
            })
            .unwrap_or_default()
    } else {
        let label = model.tr("Not joined");
        group.participant_count.map_or_else(
            || label.clone(),
            |n| format!("{} · {label}", count(model, false, n)),
        )
    };
    let labels = widget::column::with_capacity(3)
        .width(Length::Fill)
        .push(widget::text::body(title))
        .push_maybe((!line.is_empty()).then(|| {
            look::hint(line)
                .wrapping(cosmic::iced::core::text::Wrapping::None)
                .ellipsize(cosmic::iced::core::text::Ellipsize::End(
                    cosmic::iced::core::text::EllipsizeHeightLimit::Lines(1),
                ))
        }))
        .push_maybe(
            chat.filter(|chat| chat.last_activity > 0)
                .map(|chat| look::hint(util::chat_stamp(model.app.locale, chat.last_activity))),
        );
    let row = widget::row::with_children(vec![picture, labels.into()])
        .push_maybe(
            chat.filter(|chat| chat.looks_unread())
                .map(|chat| look::badge(chat.unread.max(1), chat.muted(util::now()))),
        )
        .spacing(theme::spacing().space_xxs)
        .align_y(Alignment::Center);
    row_button(
        row.into(),
        model.app.open_chat.as_deref() == Some(group.id.as_str()),
        (!model.app.joining_subgroups.contains(&group.id))
            .then(|| open_group(model, community, group)),
    )
}

pub fn view(model: &Model) -> Element<'_> {
    let Some(community) = model
        .app
        .selected_community
        .as_deref()
        .and_then(|id| model.app.community(id))
    else {
        return look::empty(
            "system-users-symbolic",
            model.tr("Communities"),
            model.tr("Choose a community on the left to inspect its announcements and groups."),
        );
    };
    let spacing = theme::spacing();
    let header = widget::row::with_children(vec![
        look::icon_button(
            "go-previous-symbolic",
            model.tr("Back to communities"),
            Message::Do(Action::SelectCommunity(None)),
        ),
        look::avatar(model.avatar(&community.id), &community.name, 40.0),
        widget::column::with_children(vec![
            widget::text::title3(&community.name).into(),
            look::hint(meta(model, community, true)).into(),
        ])
        .width(Length::Fill)
        .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing.space_xxs);
    let mut body = widget::column::with_capacity(community.subgroups.len() + 5)
        .push_maybe(announcements(model, community).map(|group| {
            widget::button::suggested(model.tr("Open Announcements"))
                .on_press(Message::Do(open_group(model, community, group)))
        }))
        .push(
            widget::button::standard(model.tr(if model.app.communities_loading {
                "Refreshing…"
            } else {
                "Refresh"
            }))
            .on_press(Message::Do(Action::RefreshCommunities)),
        )
        .push_maybe(community.description.as_ref().map(|description| {
            widget::container(widget::text::body(description))
                .padding(spacing.space_xs)
                .width(Length::Fill)
                .class(theme::Container::Card)
        }));
    for joined in [true, false] {
        let groups: Vec<_> = community
            .subgroups
            .iter()
            .filter(|group| visible(model, group) && chat(model, &group.id).is_some() == joined)
            .collect();
        if groups.is_empty() {
            continue;
        }
        let label = model.tr(if joined {
            "Groups you're in"
        } else {
            "Groups you can join"
        });
        body = body.push(widget::text::heading(format!("{label} ({})", groups.len())));
        for group in groups {
            body = body.push(if joined {
                subgroup(model, community, group)
            } else {
                join_row(model, community, group)
            });
        }
    }
    widget::column::with_children(vec![
        header.into(),
        widget::scrollable(body.spacing(spacing.space_xs))
            .height(Length::Fill)
            .into(),
    ])
    .padding(spacing.space_s)
    .spacing(spacing.space_s)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn join_row<'a>(
    model: &'a Model,
    community: &CommunityInfo,
    group: &'a CommunitySubgroup,
) -> Element<'a> {
    let joining = model.app.joining_subgroups.contains(&group.id);
    let label = model.tr(if joining { "Joining…" } else { "Join" });
    widget::row::with_children(vec![
        look::avatar(model.avatar(&group.id), &group.name, 36.0),
        widget::column::with_capacity(2)
            .width(Length::Fill)
            .push(widget::text::body(&group.name))
            .push_maybe(
                group
                    .participant_count
                    .map(|n| look::hint(count(model, false, n))),
            )
            .into(),
        widget::button::suggested(label.clone())
            .name(format!("{label} {}", group.name))
            .on_press_maybe((!joining).then(|| Message::Do(open_group(model, community, group))))
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(theme::spacing().space_xxs)
    .into()
}
