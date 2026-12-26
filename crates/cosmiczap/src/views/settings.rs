//! Searchable settings and the wallpaper preview.

#[path = "settings_controls.rs"]
mod controls;

use cosmic::iced::{Alignment, Length, widget::Id};
use cosmic::widget;
use cosmiczap_core::i18n::Locale;
use cosmiczap_core::model::{Action, Dialog, Page};
use cosmiczap_core::settings::{AccountSettings, Settings, ThemeChoice, WallpaperColor};
use cosmiczap_core::ui::settings::{SEARCH_ID, theme_detail, wallpaper_label};
use cosmiczap_core::util::search_key;

use crate::look;
use crate::model::{Element, Message, Model, Task, edit};

type Column<'a> = widget::Column<'a, Message, cosmic::Theme, cosmic::Renderer>;

pub fn view(model: &Model) -> Element<'_> {
    let spacing = cosmic::theme::spacing();
    let query = search_key(model.app.settings_search.trim());
    let mut rows = column()
        .spacing(spacing.space_l)
        .push(heading(
            model,
            "Settings",
            "Back (Esc)",
            Action::Open(Page::Chats),
        ))
        .push(
            widget::search_input(
                model.tr("Search settings"),
                model.app.settings_search.as_str(),
            )
            .id(Id::new(SEARCH_ID))
            .on_input(|value| Action::SearchSettings(value).into()),
        );
    let sections = [
        appearance(model, &query),
        chats(model, &query),
        controls::notifications(model, &query),
        controls::devices(model, &query),
        controls::privacy(model, &query),
        controls::system(model, &query),
        controls::account(model, &query),
        controls::files(model, &query),
        about(model, &query),
    ];
    if sections.iter().all(Option::is_none) {
        rows = rows.push(look::hint(
            model
                .tr("No settings match “{query}”.")
                .replace("{query}", model.app.settings_search.trim()),
        ));
    }
    for section in sections.into_iter().flatten() {
        rows = rows.push(section);
    }
    page(rows)
}

fn heading<'a>(
    model: &Model,
    title: &'static str,
    back: &'static str,
    action: Action,
) -> Element<'a> {
    widget::row::with_children(vec![
        look::icon_button("go-previous-symbolic", model.tr(back), Message::Do(action)),
        widget::text::title2(model.tr(title))
            .width(Length::Fill)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(cosmic::theme::spacing().space_xs)
    .into()
}

fn page(rows: Column<'_>) -> Element<'_> {
    widget::scrollable(
        widget::container(
            widget::container(rows)
                .max_width(640)
                .padding(cosmic::theme::spacing().space_s),
        )
        .center_x(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn column<'a>() -> Column<'a> {
    widget::column::with_capacity(8)
        .spacing(cosmic::theme::spacing().space_xs)
        .width(Length::Fill)
}

/// Keeps the English and translated labels searchable under the same section.
struct Section<'a> {
    model: &'a Model,
    query: String,
    title: &'static str,
    rows: Vec<Element<'a>>,
}

impl<'a> Section<'a> {
    fn new(model: &'a Model, query: &str, title: &'static str) -> Self {
        Self {
            model,
            query: query.to_owned(),
            title,
            rows: Vec::new(),
        }
    }

    fn matches(&self, words: &[&str]) -> bool {
        self.query.is_empty()
            || [self.title, &self.model.tr(self.title)]
                .into_iter()
                .chain(words.iter().copied())
                .any(|text| search_key(text).contains(&self.query))
    }

    fn block(&mut self, keywords: &[&'static str], content: impl Into<Element<'a>>) {
        let translated: Vec<_> = keywords.iter().map(|word| self.model.tr(word)).collect();
        let words: Vec<_> = keywords
            .iter()
            .copied()
            .chain(translated.iter().map(String::as_str))
            .collect();
        if self.matches(&words) {
            self.rows.push(content.into());
        }
    }

    fn row(&mut self, title: &'static str, detail: &'static str, control: impl Into<Element<'a>>) {
        let translated = self.model.tr(title);
        let description = self.model.tr(detail);
        self.named(translated, description, &[title, detail], control);
    }

    fn named(
        &mut self,
        title: String,
        detail: String,
        source: &[&str],
        control: impl Into<Element<'a>>,
    ) {
        let words: Vec<_> = [title.as_str(), detail.as_str()]
            .into_iter()
            .chain(source.iter().copied())
            .collect();
        if self.matches(&words) {
            let item = widget::settings::item::builder(title);
            let item = if detail.is_empty() {
                item
            } else {
                item.description(detail)
            };
            self.rows.push(item.flex_control(control).into());
        }
    }

    fn toggle(
        &mut self,
        title: &'static str,
        detail: &'static str,
        selected: bool,
        action: impl Fn(bool) -> Message + 'static,
    ) {
        self.row(title, detail, widget::toggler(selected).on_toggle(action));
    }

    fn setting(
        &mut self,
        title: &'static str,
        detail: &'static str,
        selected: bool,
        field: fn(&mut Settings) -> &mut bool,
    ) {
        self.toggle(title, detail, selected, move |value| {
            edit("change setting", move |model| {
                *field(&mut model.app.settings) = value;
                model.app.actions.push(Action::SettingsChanged);
            })
        });
    }

    fn account_setting(
        &mut self,
        title: &'static str,
        detail: &'static str,
        selected: bool,
        field: fn(&mut AccountSettings) -> &mut bool,
    ) {
        self.toggle(title, detail, selected, move |value| {
            edit("change account setting", move |model| {
                let account = model.app.account_mut();
                *field(&mut account.settings) = value;
                account.mark_settings_dirty();
            })
        });
    }

    fn finish(self) -> Option<Element<'a>> {
        (!self.rows.is_empty()).then(|| {
            widget::settings::section()
                .title(self.model.tr(self.title))
                .extend(self.rows)
                .into()
        })
    }
}

fn chooser<'a>(options: Vec<(String, Message)>, selected: Option<usize>) -> Element<'a> {
    let labels: Vec<_> = options.iter().map(|(label, _)| label.clone()).collect();
    widget::dropdown(labels, selected, move |index| {
        options
            .get(index)
            .map_or(Message::None, |(_, action)| action.clone())
    })
    .into()
}

fn action<'a>(
    model: &Model,
    label: &'static str,
    action: impl Into<Message>,
) -> widget::button::TextButton<'a, Message> {
    widget::button::standard(model.tr(label)).on_press(action.into())
}

fn appearance<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let settings = &app.settings;
    let mut section = Section::new(model, query, "Appearance");
    let choices = ThemeChoice::ALL.iter().map(|&choice| {
        (
            choice.said(app.locale).into_owned(),
            Action::SetTheme(choice).into(),
        )
    });
    let custom = app.custom_themes.picker_themes().map(|theme| {
        let name = theme
            .filename
            .strip_suffix(".json")
            .unwrap_or(&theme.filename)
            .to_owned();
        (name, Action::SetCustomTheme(theme.filename.clone()).into())
    });
    let options: Vec<_> = choices.chain(custom).collect();
    let selected = options.iter().position(|(_, action)| match action {
        Message::Do(Action::SetTheme(choice)) => {
            settings.custom_theme.is_none() && *choice == settings.theme
        }
        Message::Do(Action::SetCustomTheme(name)) => settings.custom_theme.as_ref() == Some(name),
        _ => false,
    });
    let detail = theme_detail(
        app.locale,
        app.custom_themes.status(settings.custom_theme.as_deref()),
        app.custom_themes.follows_omarchy(),
        app.accounts.len(),
    );
    section.named(
        model.tr("Theme"),
        detail.shown.into_owned(),
        &["Theme", &detail.source],
        column()
            .push(chooser(options, selected))
            .push(action(
                model,
                "Open themes folder",
                Action::OpenThemesFolder,
            ))
            .push(action(
                model,
                "How to make a theme",
                Action::OpenUrl(
                    "https://github.com/gumbarros/CosmicZap/blob/main/docs/themes.md".into(),
                ),
            )),
    );
    // COSMIC Settings choose the interface font and draw the title bar.
    let wallpaper = if app.account().settings.wallpaper_image.is_some() {
        model.tr("Image")
    } else {
        wallpaper_label(app.locale, settings.wallpaper_color_for(app.palette.dark))
    };
    section.row(
        "Wallpaper",
        "",
        widget::button::standard(wallpaper).on_press(Action::Open(Page::Wallpaper).into()),
    );
    section.row(
        "Zoom",
        "Ctrl+Plus and Ctrl+Minus work anywhere, and Ctrl+0 resets it.",
        widget::row::with_children(vec![
            look::icon_button(
                "list-remove-symbolic",
                model.tr("Smaller"),
                Message::Do(Action::ZoomBy(-0.1)),
            ),
            widget::text::body(format!("{:.0}%", settings.zoom * 100.0)).into(),
            look::icon_button(
                "list-add-symbolic",
                model.tr("Larger"),
                Message::Do(Action::ZoomBy(0.1)),
            ),
        ])
        .align_y(Alignment::Center),
    );
    let languages = std::iter::once((model.tr("Auto"), Action::SetInterfaceLanguage(None).into()))
        .chain(Locale::ALL.into_iter().map(|locale| {
            (
                locale.label().to_owned(),
                Action::SetInterfaceLanguage(Some(locale)).into(),
            )
        }))
        .collect();
    let language = settings
        .interface_language
        .and_then(|current| {
            Locale::ALL
                .iter()
                .position(|&locale| locale == current)
                .map(|i| i + 1)
        })
        .unwrap_or_default();
    section.row("Language", "", chooser(languages, Some(language)));
    section.finish()
}

fn chats<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let account = &app.account().settings;
    let mut section = Section::new(model, query, "Chats");
    section.setting(
        "Enter sends",
        "When off, Ctrl+Enter sends.",
        app.settings.enter_sends,
        |settings| &mut settings.enter_sends,
    );
    section.account_setting(
        "Download files automatically",
        "Files up to 64 MiB download as they come into view.",
        account.auto_download,
        |settings| &mut settings.auto_download,
    );
    section.account_setting("Fetch older history", "Asks your phone in the background for older messages in the open, pinned and ten most recent chats.", account.history_prefetch, |settings| &mut settings.history_prefetch);
    if cosmiczap_core::media_pause::SUPPORTED {
        section.setting(
            "Pause other media while recording or playing",
            "Music and videos in other apps resume afterwards.",
            app.settings.pause_other_media,
            |settings| &mut settings.pause_other_media,
        );
    }
    section.toggle(
        "Keep chats archived",
        "When off, a new message brings an archived chat back to the list.",
        app.settings.keep_chats_archived,
        |value| Action::SetKeepChatsArchived(value).into(),
    );
    let mut code = column().push(
        widget::secure_input(
            model.tr("Secret code"),
            model.value("settings-chat-lock-code"),
            None,
            true,
        )
        .on_input(|value| {
            edit("set chat lock code", move |model| {
                model
                    .values
                    .insert("settings-chat-lock-code", value.clone());
                model
                    .app
                    .actions
                    .push(Action::SetChatLockCode(Some(value.trim().to_owned())));
            })
        }),
    );
    if app.settings.chat_lock_code_hash.is_some() {
        code = code.push(action(
            model,
            "Clear",
            edit("clear chat lock code", |model| {
                model.values.remove("settings-chat-lock-code");
                model.app.actions.push(Action::SetChatLockCode(None));
            }),
        ));
    }
    section.row(
        "Locked chats code",
        "Opens the Locked tab on this computer. It hides chats, it does not encrypt them.",
        code,
    );
    section.finish()
}

fn about<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let mut section = Section::new(model, query, "About");
    let mut rows = super::dialogs::about(model)
        .push(action(
            model,
            "Keyboard shortcuts",
            Action::ShowDialog(Dialog::Shortcuts),
        ))
        .push(action(model, "About", Action::ShowDialog(Dialog::About)));
    if let Some(update) = &model.app.update {
        rows = rows.push(
            widget::button::suggested(
                model
                    .tr("Update to {version}")
                    .replace("{version}", &update.version),
            )
            .on_press(Action::ShowUpdate.into()),
        );
    }
    section.block(&["CosmicZap", "Keyboard shortcuts", "Source code"], rows);
    section.finish()
}

pub fn wallpaper(model: &Model) -> Element<'_> {
    let app = &model.app;
    let colors = WallpaperColor::choices(app.palette.dark);
    let options = colors
        .iter()
        .map(|&color| {
            (
                wallpaper_label(app.locale, color),
                Action::SetWallpaperColor(color).into(),
            )
        })
        .collect();
    let selected = colors
        .iter()
        .position(|&color| color == app.settings.wallpaper_color_for(app.palette.dark));
    let mut rows = column()
        .push(heading(
            model,
            "Set chat wallpaper",
            "Back to settings",
            Action::Open(Page::Settings),
        ))
        .push(
            widget::toggler(app.settings.show_wallpaper)
                .label(model.tr("Add doodles"))
                .width(Length::Fill)
                .on_toggle(|value| Action::SetWallpaperDoodles(value).into()),
        )
        .push(look::hint(
            model.tr("Show the default doodles over the selected colour."),
        ))
        .push(action(model, "Choose image…", Action::PickWallpaperImage))
        .push(chooser(options, selected));
    if app.account().settings.wallpaper_image.is_some() {
        rows = rows.push(action(model, "Remove image", Action::RemoveWallpaperImage));
    }
    let wallpaper = app.wallpaper();
    let preview: Element<'_> = if let Some(image) = model.wallpaper_image() {
        widget::image(image)
            .width(Length::Fill)
            .height(220)
            .content_fit(cosmic::iced::ContentFit::Cover)
            .into()
    } else if wallpaper.doodles {
        let ink = look::color(cosmiczap_core::wallpaper::doodle_ink(wallpaper.color));
        widget::svg(widget::svg::Handle::from_memory(
            cosmiczap_core::wallpaper::DEFAULT_SVG,
        ))
        .height(220)
        .width(Length::Fill)
        .opacity(ink.a)
        .class(cosmic::theme::Svg::custom(move |_| {
            cosmic::iced::widget::svg::Style {
                color: Some(cosmic::iced::Color { a: 1.0, ..ink }),
            }
        }))
        .into()
    } else {
        widget::space().height(220).into()
    };
    let [r, g, b, a] = wallpaper.color.to_srgba_unmultiplied();
    let color = cosmic::iced::Color::from_rgba8(r, g, b, f32::from(a) / 255.0);
    page(
        rows.push(widget::text::heading(model.tr("Wallpaper preview")))
            .push(widget::container(preview).width(Length::Fill).class(
                cosmic::theme::Container::custom(move |_| cosmic::iced::widget::container::Style {
                    background: Some(color.into()),
                    ..Default::default()
                }),
            )),
    )
}

pub fn settle(model: &mut Model) -> Task {
    let search = std::mem::take(&mut model.app.focus_settings_search);
    let form = controls::settle(model);
    if search {
        Task::batch([form, widget::text_input::focus(Id::new(SEARCH_ID))])
    } else {
        form
    }
}
