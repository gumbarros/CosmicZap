//! Emoji, GIPHY and the account's sticker shelves.

use crate::look::Clears as _;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use cosmic::{iced::Length, widget as w};
use cosmiczap_core::{
    model::{Action, Dialog, PickerTab, StickerShelf},
    ui::picker::{Row, rows_for, section_name},
};

use crate::{
    look, menu,
    model::{Element, Message, Model, Task, edit, edit_task},
};

type Column<'a> = w::Column<'a, Message, cosmic::Theme, cosmic::Renderer>;

fn field() -> w::Id {
    w::Id::new("picker-search")
}

fn button(
    model: &Model,
    label: &'static str,
    action: Action,
) -> w::button::TextButton<'static, Message> {
    w::button::standard(model.tr(label)).on_press(action.into())
}

fn choose<'a>(label: String, selected: bool, message: Message) -> w::Button<'a, Message> {
    w::button::custom(w::text::body(label))
        .padding(cosmic::theme::spacing().space_xxs)
        .class(if selected {
            cosmic::theme::Button::Suggested
        } else {
            cosmic::theme::Button::Text
        })
        .on_press(message)
}

fn card(body: Column<'_>) -> Element<'_> {
    w::container(w::scrollable(w::container(body).padding([0, 14, 0, 0])))
        .max_width(372)
        .max_height(390)
        .padding(cosmic::theme::spacing().space_xs)
        .class(cosmic::theme::Container::Card)
        .into()
}

pub fn view(model: &Model) -> Option<Element<'_>> {
    let tab = model.app.picker?;
    let tabs = [
        (PickerTab::Emoji, "Emoji"),
        (PickerTab::Gifs, "GIF"),
        (PickerTab::Stickers, "Stickers"),
    ];
    let header = tabs
        .into_iter()
        .fold(w::row::with_capacity(4), |row, (choice, label)| {
            row.push(choose(
                model.tr(label),
                tab == choice,
                Action::TogglePicker(choice).into(),
            ))
        })
        .push(look::icon_button(
            "window-close-symbolic",
            model.tr("Close"),
            Message::Do(Action::ClosePicker),
        ));
    let body = match tab {
        PickerTab::Emoji => emoji(model, false),
        PickerTab::Gifs => gifs(model),
        PickerTab::Stickers => stickers(model),
    };
    Some(card(w::column::with_capacity(2).push(header).push(body)))
}

/// The same emoji catalogue targets a message instead of the composer.
pub fn reaction(model: &Model) -> Option<Element<'_>> {
    model.app.reaction_target.as_ref()?;
    Some(card(
        w::column::with_capacity(2)
            .push(look::icon_button(
                "window-close-symbolic",
                model.tr("Close"),
                Message::Do(Action::ClosePicker),
            ))
            .push(emoji(model, true)),
    ))
}

fn emoji_action(model: &Model, reaction: bool, value: &str) -> Action {
    if reaction && let Some((chat, message)) = &model.app.reaction_target {
        Action::React {
            chat: chat.clone(),
            message: message.clone(),
            emoji: value.to_owned(),
        }
    } else {
        Action::InsertEmoji(value.to_owned())
    }
}

fn emoji(model: &Model, reaction: bool) -> Column<'_> {
    let app = &model.app;
    let query = &app.picker_search;
    let used = if reaction {
        "Frequently Used"
    } else {
        "Recent"
    };
    let reactions = if reaction {
        let mut recent = app.settings.reaction_emoji.clone();
        recent.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        recent.into_iter().map(|(value, _)| value).collect()
    } else {
        Vec::new()
    };
    let recent = if reaction {
        &reactions
    } else {
        app.picker_recent
            .as_ref()
            .unwrap_or(&app.settings.recent_emoji)
    };
    let rows = rows_for(query, recent, 7, used);
    let selected = if query.trim().is_empty() {
        app.emoji_jump
            .filter(|wanted| {
                rows.iter()
                    .any(|row| matches!(row, Row::Header(label) if label == wanted))
            })
            .or_else(|| {
                rows.iter().find_map(|row| {
                    if let Row::Header(label) = row {
                        Some(*label)
                    } else {
                        None
                    }
                })
            })
    } else {
        None
    };
    let submit = rows.iter().find_map(|row| {
        if let Row::Emoji { values, .. } = row {
            values.first().copied()
        } else {
            None
        }
    });
    let mut search = w::search_input(model.tr("Search emoji"), query)
        .id(field())
        .on_input(|value| {
            edit("search emoji", move |model| {
                model.app.picker_search.clone_from(&value);
                model.values.remove("picker.emoji.page");
            })
        })
        .clears(
            &model.app.picker_search,
            edit("clear emoji search", |model| {
                model.app.picker_search.clear()
            }),
        );
    if let Some(value) = submit {
        let action = emoji_action(model, reaction, value);
        search = search.on_submit(move |_| action.clone().into());
    }
    let mut pane = w::column::with_capacity(12)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(search);
    if let Some(selected) = selected {
        let categories = rows
            .iter()
            .filter_map(|row| {
                let Row::Header(label) = *row else {
                    return None;
                };
                Some(
                    choose(
                        section_name(app.locale, label).into_owned(),
                        label == selected,
                        edit("choose emoji category", move |model| {
                            model.app.emoji_jump = Some(label);
                            model.values.remove("picker.emoji.page");
                        }),
                    )
                    .into(),
                )
            })
            .collect::<Vec<_>>();
        pane = pane.push(horizontal(w::row::with_children(categories).into()));
    }
    let mut show = selected.is_none();
    let (start, end) = page(model, "picker.emoji.page", 12);
    let mut count = 0;
    for row in rows {
        match row {
            Row::Header(label) => {
                show = selected.is_none_or(|selected| selected == label);
                if show {
                    pane = pane.push(look::hint(section_name(app.locale, label)));
                }
            }
            Row::Emoji { values, .. } if show => {
                if (start..end).contains(&count) {
                    pane = pane.push(w::row::with_children(
                        values
                            .into_iter()
                            .map(|value| {
                                let name = cosmiczap_core::emoji::lookup(value)
                                    .map_or(value, |emoji| emoji.name());
                                let button = w::button::custom(w::text(value).size(22))
                                    .class(look::row_class())
                                    .padding(4)
                                    .name(name)
                                    .on_press(emoji_action(model, reaction, value).into());
                                let tones = cosmiczap_core::emoji::lookup(value)
                                    .and_then(|emoji| emoji.skin_tones())
                                    .into_iter()
                                    .flatten()
                                    .filter(|tone| tone.as_str() != value)
                                    .map(|tone| {
                                        menu::item(
                                            tone.as_str(),
                                            "face-smile-symbolic",
                                            emoji_action(model, reaction, tone.as_str()),
                                        )
                                    })
                                    .collect();
                                menu::context(button, tones)
                            })
                            .collect::<Vec<_>>(),
                    ));
                }
                count += 1;
            }
            _ => {}
        }
    }
    pane.push(pages(model, "picker.emoji.page", start != 0, count > end))
}

fn gifs(model: &Model) -> Column<'_> {
    let app = &model.app;
    let mut column = w::column::with_capacity(14).spacing(cosmic::theme::spacing().space_xxs);
    let bad = app.gif_error.as_ref().is_some_and(|error| error.bad_key);
    if app.settings.effective_giphy_key().is_none() || bad {
        if let Some(error) = &app.gif_error {
            column = column.push(look::hint(error.message.as_str()));
        }
        let notice = if bad {
            "This GIPHY API key was rejected. Create a free key at developers.giphy.com and paste it here. It is saved in your settings."
        } else {
            "GIF search needs a GIPHY API key. Create a free key at developers.giphy.com and paste it here. It is saved in your settings."
        };
        return column
            .push(w::text::body(model.tr(notice)))
            .push(button(
                model,
                "developers.giphy.com",
                Action::OpenUrl("https://developers.giphy.com/".to_owned()),
            ))
            .push(
                w::secure_input(
                    model.tr("GIPHY API key"),
                    &app.settings.giphy_key,
                    None,
                    true,
                )
                .on_input(|value| {
                    edit("set GIPHY key", move |model| {
                        model.app.settings.giphy_key.clone_from(&value);
                        model.app.actions.push(Action::SettingsChanged);
                    })
                })
                .on_submit(|_| {
                    edit("load GIFs with key", |model| {
                        model
                            .app
                            .actions
                            .push(Action::SearchGifs(model.app.gif_query.clone()));
                    })
                }),
            );
    }
    let repeat = app.gif_next_offset.is_some() && !app.gif_pending;
    let prior = app.gif_query.clone();
    column = column.push(
        w::search_input(model.tr("Search GIFs via GIPHY"), &app.picker_search)
            .id(field())
            .on_input(|value| {
                edit("GIF query", move |model| {
                    model.app.picker_search.clone_from(&value);
                })
            })
            .clears(
                &model.app.picker_search,
                edit("clear GIF query", |model| model.app.picker_search.clear()),
            )
            .on_submit(move |query| {
                edit("submit GIF query", {
                    let prior = prior.clone();
                    move |model| {
                        if repeat && query.trim() == prior.trim() {
                            model.app.actions.push(Action::MoreGifs);
                        } else {
                            model.values.remove("picker.gif.page");
                            model.app.actions.push(Action::SearchGifs(query.clone()));
                        }
                    }
                })
            }),
    );
    if app.gif_pending {
        column = column.push(look::hint(model.tr("Searching…")));
    } else if let Some(error) = &app.gif_error {
        column = column.push(look::hint(error.message.as_str()));
    } else if app.gif_results.is_empty() {
        column = column.push(look::hint(
            model.tr("Search for a GIF or browse trending results."),
        ));
    }
    let (start, end) = page(model, "picker.gif.page", 18);
    let mut rows = w::column::with_capacity(6);
    for group in app
        .gif_results
        .iter()
        .skip(start)
        .take(end - start)
        .collect::<Vec<_>>()
        .chunks(3)
    {
        let mut row = w::row::with_capacity(3);
        for gif in group {
            let picture = gif.animated.as_deref().or(gif.still.as_deref());
            let tile = w::button::custom(media_tile(model, picture, 84.0))
                .class(cosmic::theme::Button::Transparent)
                .name(model.tr("GIF"))
                .on_press(Action::SendGif((*gif).clone()).into());
            let mut hover = w::mouse_area(tile);
            if gif.animated.is_none()
                && let Some((url, extension)) = &gif.animated_source
            {
                hover = hover.on_enter(
                    Action::FetchGifAnimation {
                        id: gif.id.clone(),
                        url: url.clone(),
                        extension: extension.clone(),
                    }
                    .into(),
                );
            } else if let Some(path) = &gif.animated {
                hover = hover.on_enter(load_animation(path.clone()));
            }
            row = row.push(hover);
        }
        rows = rows.push(row);
    }
    column = column.push(rows).push(pages(
        model,
        "picker.gif.page",
        start != 0,
        app.gif_results.len() > end,
    ));
    if repeat {
        column = column.push(button(
            model,
            if app.gif_error.is_some() {
                "Retry"
            } else {
                "Load more"
            },
            Action::MoreGifs,
        ));
    }
    column
}

fn stickers(model: &Model) -> Column<'_> {
    let app = &model.app;
    let shelves = [
        (StickerShelf::Recent, model.tr("Recent")),
        (StickerShelf::Favorites, model.tr("Favorites")),
        (StickerShelf::Received, model.tr("Received")),
    ]
    .into_iter()
    .chain(
        app.sticker_packs
            .iter()
            .map(|pack| (StickerShelf::Pack(pack.dir.clone()), pack.name.clone())),
    )
    .chain([(StickerShelf::Add, model.tr("Add"))]);
    let strip = shelves
        .map(|(shelf, label)| {
            choose(
                label,
                app.sticker_shelf == shelf,
                Message::Batch(vec![
                    edit("reset sticker page", |model| {
                        model.values.remove("picker.sticker.page");
                    }),
                    Action::SelectStickerShelf(shelf).into(),
                ]),
            )
            .into()
        })
        .collect::<Vec<_>>();
    let mut column = w::column::with_capacity(10)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(
            w::search_input(
                model.tr("Search by emoji, word, or pack"),
                &app.sticker_search,
            )
            .id(field())
            .on_input(|value| {
                edit("search stickers", move |model| {
                    model.app.sticker_search.clone_from(&value);
                    model.values.remove("picker.sticker.page");
                })
            })
            .clears(
                &model.app.sticker_search,
                edit("clear sticker search", |model| {
                    model.app.sticker_search.clear()
                }),
            ),
        )
        .push(horizontal(w::row::with_children(strip).into()));
    let shelf = &app.sticker_shelf;
    let query = app.sticker_search.trim();
    if query.is_empty() && *shelf == StickerShelf::Add {
        return column.push(add_page(model));
    }
    let search;
    let pack = app.selected_pack();
    let (paths, empty) = if !query.is_empty() {
        search = cosmiczap_core::sticker_search::search(
            &cosmiczap_core::sticker_search::Library {
                recent: &app.stickers,
                favorites: &app.stickers_saved,
                received: &app.stickers_received,
                packs: &app.sticker_packs,
                emojis: &app.sticker_emojis,
            },
            query,
        );
        (search.as_slice(), "No stickers match your search.")
    } else {
        match shelf {
            StickerShelf::Recent => (
                &app.stickers[..],
                if app.stickers_pending {
                    "Loading your stickers…"
                } else {
                    "Stickers you send appear here."
                },
            ),
            StickerShelf::Favorites => (
                &app.stickers_saved[..],
                "Right-click any sticker to add it to your favorites. They stay in sync with your phone.",
            ),
            StickerShelf::Received => (
                &app.stickers_received[..],
                "Stickers people send you appear here.",
            ),
            StickerShelf::Pack(_) => (
                pack.map_or(&[][..], |pack| pack.stickers.as_slice()),
                "Nothing here yet. Right-click any sticker to add it to this pack.",
            ),
            StickerShelf::Add => (&[][..], "No stickers match your search."),
        }
    };
    if query.is_empty()
        && let Some(pack) = pack
    {
        column = column
            .push(w::text::heading(pack.name.clone()))
            .push(button(
                model,
                "Remove this pack",
                Action::ShowDialog(Dialog::ConfirmRemoveStickerPack {
                    dir: pack.dir.clone(),
                    name: pack.name.clone(),
                }),
            ));
        if !paths.is_empty() {
            column = column.push(button(
                model,
                "Send this pack to the chat",
                Action::ShareStickerPack(pack.dir.clone()),
            ));
        }
    }
    if paths.is_empty() {
        return column.push(look::hint(model.tr(empty)));
    }
    let (start, end) = page(model, "picker.sticker.page", 30);
    for group in paths
        .iter()
        .skip(start)
        .take(end - start)
        .collect::<Vec<_>>()
        .chunks(5)
    {
        let tiles = group
            .iter()
            .map(|path| {
                let supported = path.extension().is_none_or(|ext| ext != "was");
                let tile = w::button::custom(media_tile(model, Some(path), 52.0))
                    .class(cosmic::theme::Button::Transparent)
                    .name(model.tr("Sticker"))
                    .on_press_maybe(supported.then(|| Action::SendSticker((*path).clone()).into()));
                let items = if supported {
                    sticker_menu(model, path, query.is_empty())
                } else {
                    Vec::new()
                };
                w::mouse_area(menu::context(tile, items))
                    .on_enter(load_animation((*path).clone()))
                    .into()
            })
            .collect::<Vec<_>>();
        column = column.push(w::row::with_children(tiles));
    }
    column.push(pages(
        model,
        "picker.sticker.page",
        start != 0,
        paths.len() > end,
    ))
}

fn sticker_menu(model: &Model, path: &Path, on_shelf: bool) -> Vec<menu::Item> {
    let app = &model.app;
    let mut items = vec![
        if on_shelf && app.sticker_shelf == StickerShelf::Favorites {
            menu::item(
                model.tr("Remove from favorites"),
                "starred-symbolic",
                Action::ForgetSticker(path.to_owned()),
            )
        } else {
            menu::item(
                model.tr("Add to favorites"),
                "starred-symbolic",
                Action::SaveSticker(path.to_owned()),
            )
        },
    ];
    if on_shelf && app.sticker_shelf == StickerShelf::Recent {
        items.push(menu::item(
            model.tr("Remove from recents"),
            "edit-delete-symbolic",
            Action::RemoveRecentSticker(path.to_owned()),
        ));
    }
    for pack in app.sticker_packs.iter().filter(|pack| pack.local) {
        let member = pack
            .stickers
            .iter()
            .any(|other| other.file_name() == path.file_name());
        items.push(menu::choice(
            pack.name.clone(),
            member,
            Action::SetStickerPack {
                pack: pack.dir.clone(),
                sticker: path.to_owned(),
                member: !member,
            },
        ));
    }
    items
}

fn add_page(model: &Model) -> Column<'_> {
    let app = &model.app;
    w::column::with_capacity(12).spacing(cosmic::theme::spacing().space_xxs)
        .push(w::text::heading(model.tr("Import a pack")))
        .push(w::text::body(model.tr("Paste a signal.art link from signalstickers.org, or open a .wastickers file.")))
        .push(w::text_input(model.tr("Paste a signal.art link"),&app.sticker_link)
            .on_input(|value| edit("sticker pack link",move |model| model.app.sticker_link.clone_from(&value)))
            .on_submit(|url| Action::ImportStickerUrl(url.trim().to_owned()).into()))
        .push(button(model,"Find packs",Action::OpenUrl("https://signalstickers.org/".to_owned())))
        .push(button(model,"Open file",Action::PickStickerArchive))
        .push_maybe(app.sticker_import_pending.then(|| look::hint(model.tr("Importing the pack…"))))
        .push(w::text::heading(model.tr("Make your own")))
        .push(w::text::body(model.tr("Start a pack, then right-click any sticker to add it. Or turn a picture into a sticker.")))
        .push(w::text_input(model.tr("New pack…"),&app.sticker_pack_name)
            .on_input(|value| edit("name sticker pack",move |model| model.app.sticker_pack_name.clone_from(&value)))
            .on_submit(|value| Action::CreateStickerPack(value.trim().to_owned()).into()))
        .push(w::button::standard(model.tr("Create pack")).on_press_maybe((!app.sticker_pack_name.trim().is_empty())
            .then(|| Action::CreateStickerPack(app.sticker_pack_name.trim().to_owned()).into())))
        .push(button(model,"Make a sticker from a picture…",Action::PickStickerPicture))
}

fn horizontal(content: Element<'_>) -> Element<'_> {
    w::scrollable(content)
        .direction(cosmic::iced::widget::scrollable::Direction::Horizontal(
            Default::default(),
        ))
        .into()
}

fn page(model: &Model, key: &'static str, size: usize) -> (usize, usize) {
    let start = model
        .value(key)
        .parse::<usize>()
        .unwrap_or(0)
        .saturating_mul(size);
    (start, start.saturating_add(size))
}

fn pages<'a>(model: &Model, key: &'static str, previous: bool, next: bool) -> Element<'a> {
    let step = |delta| {
        edit("picker page", move |model| {
            let page = model
                .value(key)
                .parse::<usize>()
                .unwrap_or(0)
                .saturating_add_signed(delta);
            model.values.insert(key, page.to_string());
        })
    };
    w::row::with_capacity(2)
        .push_maybe(
            previous
                .then(|| look::icon_button("go-previous-symbolic", model.tr("Previous"), step(-1))),
        )
        .push_maybe(next.then(|| look::icon_button("go-next-symbolic", model.tr("Next"), step(1))))
        .into()
}

/// Keep only the currently hovered animation in the picker.
type Animation = (
    PathBuf,
    Instant,
    Option<Arc<Vec<(Arc<cosmiczap_core::egui::ColorImage>, Duration)>>>,
);
const ANIMATION_FRAME: &str = "picker.animation.frame";

fn animation_key() -> cosmiczap_core::egui::Id {
    cosmiczap_core::egui::Id::unique("cosmic-picker-animation")
}

fn load_animation(path: PathBuf) -> Message {
    edit_task("load sticker or GIF preview", move |model| {
        animate(model, &path)
    })
}

pub(super) fn animate(model: &mut Model, path: &Path) -> Task {
    if model
        .ctx
        .data(|data| data.get_temp::<Animation>(animation_key()))
        .is_some_and(|(active, _, _)| active == path)
    {
        return Task::none();
    }
    model.ctx.data_mut(|data| {
        data.insert_temp::<Animation>(animation_key(), (path.to_owned(), Instant::now(), None))
    });
    model.frames.remove(ANIMATION_FRAME);
    let path = path.to_owned();
    let account = model.app.account().id.clone();
    Task::perform(
        async move {
            let source = path.clone();
            let frames = tokio::task::spawn_blocking(move || {
                let decoded = cosmiczap_core::animation::decode(&source, 120)?;
                Some(Arc::new(
                    decoded
                        .frames
                        .into_iter()
                        .map(|(image, delay)| (Arc::new(image), delay))
                        .collect(),
                ))
            })
            .await
            .ok()
            .flatten();
            (path, frames)
        },
        move |(path, frames)| {
            let account = account.clone();
            cosmic::Action::App(edit("keep picker animation", move |model| {
                if model.app.account().id == account {
                    model.ctx.data_mut(|data| {
                        if data
                            .get_temp::<Animation>(animation_key())
                            .is_some_and(|(active, _, _)| active == path)
                        {
                            data.insert_temp::<Animation>(
                                animation_key(),
                                (path.clone(), Instant::now(), frames.clone()),
                            );
                        }
                    });
                }
            }))
        },
    )
}

pub(super) fn animated(model: &Model, path: &Path) -> Option<w::image::Handle> {
    let (active, _, _) = model
        .ctx
        .data(|data| data.get_temp::<Animation>(animation_key()))?;
    (active == path)
        .then(|| model.frames.get(ANIMATION_FRAME))
        .flatten()
        .map(|frame| frame.handle.clone())
}

fn media_tile<'a>(model: &Model, path: Option<&Path>, side: f32) -> Element<'a> {
    if let Some(path) = path {
        let handle = animated(model, path).unwrap_or_else(|| w::image::Handle::from_path(path));
        w::image(handle).width(side).height(side).into()
    } else {
        w::container(look::symbol("image-x-generic-symbolic", 32))
            .center(Length::Fixed(side))
            .into()
    }
}

pub fn settle(model: &mut Model) -> Task {
    if model.app.picker.is_none() && model.app.sticker_view.is_none() {
        model.frames.remove(ANIMATION_FRAME);
        model
            .ctx
            .data_mut(|data| data.remove::<Animation>(animation_key()));
    }
    if let Some((_, started, Some(frames))) = model
        .ctx
        .data(|data| data.get_temp::<Animation>(animation_key()))
    {
        let total: u128 = frames
            .iter()
            .map(|(_, delay)| delay.as_millis().max(16))
            .sum();
        if total != 0 {
            let at = started.elapsed().as_millis() % total;
            let mut end = 0;
            for (image, delay) in frames.iter() {
                end += delay.as_millis().max(16);
                if end > at {
                    model.keep_frame(ANIMATION_FRAME, image);
                    if frames.len() > 1 && model.focused {
                        model
                            .ctx
                            .request_repaint_after(Duration::from_millis((end - at) as u64));
                    }
                    break;
                }
            }
        }
    }
    if (model.app.picker.is_some() || model.app.reaction_target.is_some())
        && std::mem::take(&mut model.app.picker_focus)
    {
        return w::text_input::focus(field());
    }
    Task::none()
}
