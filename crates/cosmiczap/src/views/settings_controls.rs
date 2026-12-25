//! Settings backed by account state, device discovery, and local files.

use cosmic::iced::{Length, widget::Id};
use cosmic::widget;
use cosmiczap_core::app_lock::{Form, FormError, FormMode, MIN_PASSWORD_CHARS};
use cosmiczap_core::calls::DeviceKind;
use cosmiczap_core::i18n::{Locale, pgettext};
use cosmiczap_core::model::{Action, Dialog};
use cosmiczap_core::privacy::{PrivacyChoice, PrivacyKind};
use cosmiczap_core::settings::{AutoLock, NotificationLimit, NotificationSound, TrayIcon};
use cosmiczap_core::ui::settings::{default_device_label, device_label, listed_devices};

use super::{Section, action, chooser, column};
use crate::look;
use crate::model::{Element, Message, Model, Task, edit};

pub(super) fn notifications<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let settings = &app.account().settings;
    let mut section = Section::new(model, query, "Notifications");
    section.account_setting(
        "Desktop notifications",
        "For chats you are not looking at. Muted chats stay quiet.",
        settings.notifications,
        |settings| &mut settings.notifications,
    );
    if settings.notifications {
        section.setting(
            "Show message content in notifications",
            "When off, they say only “New message”.",
            app.settings.notification_content,
            |settings| &mut settings.notification_content,
        );
        section.row("Message sound", "", sound(model, false));
        let limits = NotificationLimit::ALL
            .into_iter()
            .map(|limit| {
                (
                    limit.label(app.locale).into_owned(),
                    edit("notification limit", move |model| {
                        let account = model.app.account_mut();
                        account.settings.limit_notifications = limit;
                        account.mark_settings_dirty();
                    }),
                )
            })
            .collect();
        section.row("Limit repeat notifications", "After one notification, a chat stays quiet for 10 minutes. Opening the chat resets this. In groups, mentions and replies to you still notify.",
            chooser(limits, NotificationLimit::ALL.iter().position(|&limit| limit == settings.limit_notifications)));
        section.setting(
            "Play sounds for group messages",
            "When off, only mentions and replies to you make a sound.",
            app.settings.group_sounds,
            |settings| &mut settings.group_sounds,
        );
        section.row(
            "Mention sound",
            "When a group mentions you or replies to you.",
            sound(model, true),
        );
    }
    section.finish()
}

fn sound(model: &Model, mention: bool) -> Element<'_> {
    let app = &model.app;
    let current = if mention {
        &app.settings.mention_sound
    } else {
        &app.settings.message_sound
    };
    let mut options: Vec<_> = [
        (NotificationSound::Receive, model.tr("Pidgin")),
        (NotificationSound::Alert, model.tr("Pidgin alert")),
        (NotificationSound::System, model.tr("System default")),
        (
            NotificationSound::None,
            pgettext(app.locale, "sound", "None").into_owned(),
        ),
    ]
    .into_iter()
    .map(|(sound, label)| {
        (
            label,
            Action::SetNotificationSound { mention, sound }.into(),
        )
    })
    .collect();
    let selected = options.iter().position(|(_, action)| matches!(action, Message::Do(Action::SetNotificationSound { sound, .. }) if sound == current));
    let selected = if let NotificationSound::Custom(path) = current {
        let index = options.len();
        options.push((
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| model.tr("Custom")),
            Message::None,
        ));
        Some(index)
    } else {
        selected
    };
    options.push((
        model.tr("Choose a file…"),
        Action::PickNotificationSound { mention }.into(),
    ));
    let mut rows = column().push(chooser(options, selected));
    if !matches!(current, NotificationSound::System | NotificationSound::None) {
        rows = rows.push(look::icon_button(
            "media-playback-start-symbolic",
            model.tr("Play"),
            Message::Do(Action::PreviewSound(current.clone())),
        ));
    }
    rows.into()
}

pub(super) fn devices<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let mut section = Section::new(model, query, "Audio and video");
    for (kind, title, detail) in [
        (
            DeviceKind::Microphone,
            "Microphone",
            "For voice messages and calls.",
        ),
        (
            DeviceKind::Speaker,
            "Speaker",
            "For voice messages, videos, sounds and calls. A sound already playing finishes where it started.",
        ),
        (DeviceKind::Camera, "Camera", "For video calls."),
    ] {
        let known = listed_devices(app, kind);
        let preferences = &app.settings.devices;
        let current = preferences.get(kind);
        let mut choices = vec![(
            default_device_label(app.locale, kind),
            Action::SetPreferredDevice(kind, None).into(),
        )];
        choices.extend(known.iter().map(|(id, name)| {
            (
                name.clone(),
                Action::SetPreferredDevice(kind, Some(id.clone())).into(),
            )
        }));
        let selected = match current {
            None => 0,
            Some(current) => known
                .iter()
                .position(|(id, _)| id == current)
                .map(|index| index + 1)
                .unwrap_or_else(|| {
                    let index = choices.len();
                    choices.push((
                        device_label(app.locale, preferences, kind, &known),
                        Message::None,
                    ));
                    index
                }),
        };
        section.row(title, detail, chooser(choices, Some(selected)));
    }
    section.finish()
}

pub(super) fn privacy<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let account = &app.account().settings;
    let mut section = Section::new(model, query, "Privacy");
    section.account_setting(
        "Send read receipts",
        if app.account_receipts_off {
            "Off for your account, so only groups get them."
        } else {
            "Let people see when you read their messages."
        },
        account.send_read_receipts,
        |settings| &mut settings.send_read_receipts,
    );
    section.account_setting(
        "Show when you are typing",
        "",
        account.send_typing,
        |settings| &mut settings.send_typing,
    );
    app_lock(model, &mut section);
    section.row(
        "Blocked contacts",
        "",
        action(model, "Manage", Action::ShowDialog(Dialog::BlockedContacts)),
    );
    let snapshot = &app.account_privacy;
    let note = if snapshot.fetch_failed {
        Some("Could not load your account privacy. Trying again when CosmicZap reconnects.")
    } else if !app.is_connected() {
        Some("Connect to WhatsApp to change your account privacy.")
    } else if !snapshot.loaded {
        Some("Loading your account privacy…")
    } else {
        None
    };
    if let Some(note) = note {
        section.block(&[], look::hint(model.tr(note)));
    }
    for kind in PrivacyKind::ALL {
        let Some(current) = snapshot.get(kind) else {
            continue;
        };
        let available = app.is_connected() && snapshot.editable() && !snapshot.pending(kind);
        let mut detail = kind.hint(app.locale).into_owned();
        if current == PrivacyChoice::Except {
            if !detail.is_empty() {
                detail.push(' ');
            }
            detail.push_str(&model.tr("Change who is excluded on your phone."));
        }
        let control = if available {
            let mut choices: Vec<_> = kind
                .choices()
                .iter()
                .copied()
                .map(|choice| {
                    (
                        choice.label(app.locale).into_owned(),
                        Action::SetAccountPrivacy { kind, choice }.into(),
                    )
                })
                .collect();
            let selected = kind
                .choices()
                .iter()
                .position(|&choice| choice == current)
                .unwrap_or_else(|| {
                    let index = choices.len();
                    choices.push((current.label(app.locale).into_owned(), Message::None));
                    index
                });
            chooser(choices, Some(selected))
        } else {
            widget::button::standard(current.label(app.locale)).into()
        };
        section.named(
            kind.label(app.locale).into_owned(),
            detail,
            &[&kind.label(Locale::English), &kind.hint(Locale::English)],
            control,
        );
    }
    section.finish()
}

fn app_lock<'a>(model: &'a Model, section: &mut Section<'a>) {
    let app = &model.app;
    let enabled = app.settings.app_lock_hash.is_some();
    let mut rows = column();
    if enabled {
        rows = rows
            .push(action(
                model,
                "Turn off…",
                Action::AppLockForm(Some(FormMode::TurnOff)),
            ))
            .push(action(
                model,
                "Change password…",
                Action::AppLockForm(Some(FormMode::Change)),
            ));
    } else {
        rows = rows.push(action(
            model,
            "Set password…",
            Action::AppLockForm(Some(FormMode::Set)),
        ));
    }
    section.row("App lock", "Asks for a password at start and after a while unused. It keeps people using this computer out of your chats and encrypts nothing more. A forgotten password means unlinking.", rows);
    if let Some(form) = &app.app_lock.form {
        section.block(&["App lock", "Lock after"], lock_form(model, form));
    }
    if enabled {
        let choices = AutoLock::ALL
            .into_iter()
            .map(|after| {
                (
                    after.label(app.locale).into_owned(),
                    Action::SetAutoLock(after).into(),
                )
            })
            .collect();
        section.row("Lock after", "Time without using CosmicZap, also counted while it is in the tray. Ctrl+Shift+L locks it at once.",
            chooser(choices, AutoLock::ALL.iter().position(|&after| after == app.settings.app_lock_after)));
    }
}

fn lock_form<'a>(model: &Model, form: &'a Form) -> Element<'a> {
    let (title, submit) = match form.mode {
        FormMode::Set => ("Set an app lock password", "Turn on"),
        FormMode::Change => ("Change the app lock password", "Change password"),
        FormMode::TurnOff => ("Turn off the app lock", "Turn off"),
    };
    let mut rows = column().push(widget::text::heading(model.tr(title)));
    let mut fields = Vec::new();
    if form.mode != FormMode::Set {
        fields.push((
            "app-lock-current",
            model.tr("Current password"),
            form.current.as_str(),
        ));
    }
    let count = MIN_PASSWORD_CHARS.to_string();
    if form.mode != FormMode::TurnOff {
        fields.push((
            "app-lock-new",
            model
                .tr("New password, at least {count} characters")
                .replace("{count}", &count),
            form.new.as_str(),
        ));
        fields.push((
            "app-lock-confirm",
            model.tr("Type the new password again"),
            form.confirm.as_str(),
        ));
    }
    for (id, label, value) in fields {
        let mut input = widget::secure_input(label, value, None, true).id(Id::new(id));
        if !form.busy {
            input = input
                .on_input(move |value| {
                    edit("app lock form", move |model| {
                        if let Some(form) = &mut model.app.app_lock.form {
                            match id {
                                "app-lock-current" => form.current.clone_from(&value),
                                "app-lock-new" => form.new.clone_from(&value),
                                _ => form.confirm.clone_from(&value),
                            }
                        }
                    })
                })
                .on_submit(|_| Action::SubmitAppLockForm.into());
        }
        rows = rows.push(input);
    }
    if let Some(error) = form.error {
        rows = rows.push(widget::text::body(match error {
            FormError::TooShort => model
                .tr("The password needs at least {count} characters.")
                .replace("{count}", &count),
            FormError::Mismatch => model.tr("The two new passwords are different."),
            FormError::WrongCurrent => model.tr("Wrong password. Try again."),
        }));
    }
    rows = rows.push(
        widget::button::suggested(model.tr(submit))
            .on_press_maybe((!form.busy).then_some(Action::SubmitAppLockForm.into())),
    );
    if form.busy {
        rows = rows.push(widget::progress_bar::indeterminate_circular().size(16.0));
    } else {
        rows = rows.push(action(model, "Cancel", Action::AppLockForm(None)));
    }
    rows.into()
}

pub(super) fn settle(model: &mut Model) -> Task {
    const KEY: &str = "settings-lock-form";
    if model.app.page != cosmiczap_core::model::Page::Settings {
        model.values.remove(KEY);
        model.values.remove("settings-chat-lock-code");
        return Task::none();
    }
    let Some(form) = model.app.app_lock.form.as_ref().filter(|form| !form.busy) else {
        model.values.remove(KEY);
        return Task::none();
    };
    let id = if form.mode == FormMode::Set {
        "app-lock-new"
    } else {
        "app-lock-current"
    };
    if model.values.insert(KEY, id.into()).as_deref() != Some(id) {
        widget::text_input::focus(Id::new(id))
    } else {
        Task::none()
    }
}

pub(super) fn system<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let settings = &app.settings;
    let mut section = Section::new(model, query, "System");
    let (label, hint) = if cfg!(target_os = "macos") {
        (
            "Show in the menu bar",
            "Closing the window keeps CosmicZap in the Dock. Quit with Ctrl+Q.",
        )
    } else {
        (
            "Keep running when the window closes",
            "Quit from the tray or with Ctrl+Q.",
        )
    };
    section.setting(
        label,
        hint,
        settings.keep_running_in_background,
        |settings| &mut settings.keep_running_in_background,
    );
    if !cfg!(target_os = "macos") {
        let kinds = [
            (TrayIcon::Colour, "Colour"),
            (TrayIcon::White, "White"),
            (TrayIcon::Black, "Black"),
        ];
        let options = kinds
            .into_iter()
            .map(|(icon, color)| {
                (
                    pgettext(app.locale, "tray icon", color).into_owned(),
                    edit("tray icon", move |model| {
                        model.app.settings.tray_icon = icon;
                        model.app.actions.push(Action::SettingsChanged);
                    }),
                )
            })
            .collect();
        section.row(
            "Tray icon",
            "White or black can match your panel or taskbar.",
            chooser(
                options,
                kinds
                    .iter()
                    .position(|(icon, _)| *icon == settings.tray_icon),
            ),
        );
    }
    if let Some(start) = app.start_with_system {
        section.toggle(
            "Start at login",
            "Starts in the tray, without a window.",
            start,
            |value| Action::SetStartWithSystem(value).into(),
        );
    }
    section.setting(
        "Check for updates",
        "Asks GitHub once a day, sending only the CosmicZap version.",
        settings.check_for_updates,
        |settings| &mut settings.check_for_updates,
    );
    section.setting("Download updates automatically", "You still choose when to restart. Package managers and Flatpak update CosmicZap themselves.", settings.download_updates_automatically, |settings| &mut settings.download_updates_automatically);
    let environment = settings
        .proxy
        .is_empty()
        .then(cosmiczap_core::proxy::for_whatsapp)
        .flatten();
    let description = if cosmiczap_core::proxy::downloads_blocked() {
        model.tr("This proxy address can't be used for downloads, so they are blocked. Check the user name and password.")
    } else if let Some(proxy) = environment {
        model
            .tr("Using {proxy} from the environment.")
            .replace("{proxy}", &proxy.redacted())
    } else {
        model.tr("For WhatsApp, media, and updates. Empty uses ALL_PROXY or HTTPS_PROXY.")
    };
    let apply_proxy = edit("apply proxy", |model| {
        if let Some(draft) = model.values.remove("proxy-draft") {
            model.app.actions.push(Action::SetProxy(draft));
        }
    });
    let proxy = model.values.get("proxy-draft").unwrap_or(&settings.proxy);
    section.named(
        model.tr("Proxy"),
        description,
        &[
            "Proxy",
            "For WhatsApp, media, and updates. Empty uses ALL_PROXY or HTTPS_PROXY.",
        ],
        widget::text_input(model.tr("socks5h://127.0.0.1:9050"), proxy.as_str())
            .on_input(|value| {
                edit("proxy draft", move |model| {
                    model.values.insert("proxy-draft", value.clone());
                })
            })
            .on_unfocus(apply_proxy.clone())
            .on_submit(move |_| apply_proxy.clone()),
    );
    section.row(
        "GIPHY API key",
        if cosmiczap_core::settings::BUILT_IN_GIPHY_KEY.is_some() {
            "For GIF search. Replaces the key this build includes."
        } else {
            "For GIF search. Get a free key at developers.giphy.com."
        },
        widget::text_input("", settings.giphy_key.as_str()).on_input(|value| {
            edit("GIF search key", move |model| {
                model.app.settings.giphy_key.clone_from(&value);
                model.app.actions.push(Action::SettingsChanged);
            })
        }),
    );
    section.finish()
}

pub(super) fn account<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let mut section = Section::new(model, query, "Account");
    let me = app.me.as_deref().unwrap_or_default();
    let name = app.me_name.as_deref().unwrap_or_default();
    let picture = model.avatar_full(me).or_else(|| model.avatar(me));
    let avatar = widget::button::custom(look::avatar(picture, name, 56.0))
        .class(cosmic::theme::Button::Transparent)
        .name(model.tr("Change profile picture"))
        .on_press(Action::PickProfilePicture.into());
    let mut rows = column().push(avatar);
    if model.is_open("profile-draft") {
        let save = edit("save profile", |model| {
            let name = model.values.remove("profile-name").unwrap_or_default();
            let about = model.values.remove("profile-about").unwrap_or_default();
            model.open.remove("profile-draft");
            let name = name.trim();
            let about = about.trim();
            let changed_name = (!name.is_empty() && model.app.me_name.as_deref() != Some(name))
                .then(|| name.to_owned());
            let changed_about = (model.app.me_about.as_deref().unwrap_or_default() != about)
                .then(|| about.to_owned());
            if changed_name.is_some() || changed_about.is_some() {
                model.app.actions.push(Action::SetProfile {
                    name: changed_name,
                    about: changed_about,
                });
            }
        });
        for (key, hint, limit) in [
            ("profile-name", model.tr("Your name"), 25),
            (
                "profile-about",
                pgettext(app.locale, "profile", "About").into_owned(),
                139,
            ),
        ] {
            let submit = save.clone();
            rows = rows.push(
                widget::text_input(hint, model.value(key))
                    .on_input(move |value| {
                        edit("profile draft", move |model| {
                            model
                                .values
                                .insert(key, value.chars().take(limit).collect());
                        })
                    })
                    .on_submit(move |_| submit.clone()),
            );
        }
        rows = rows.push(action(model, "Save", save)).push(action(
            model,
            "Cancel",
            edit("cancel profile", |model| {
                model.open.remove("profile-draft");
                model.values.remove("profile-name");
                model.values.remove("profile-about");
            }),
        ));
    } else {
        let shown = if name.is_empty() {
            model.tr("Linked device")
        } else {
            name.to_owned()
        };
        rows = rows
            .push(widget::text::heading(shown))
            .push(look::hint(
                cosmiczap_core::model::phone_of(me)
                    .map(cosmiczap_core::util::phone)
                    .unwrap_or_else(|| me.to_owned()),
            ))
            .push_maybe(app.me_about.as_deref().map(look::hint))
            .push(action(
                model,
                "Edit your name and About",
                edit("edit profile", |model| {
                    model.values.insert(
                        "profile-name",
                        model.app.me_name.clone().unwrap_or_default(),
                    );
                    model.values.insert(
                        "profile-about",
                        model.app.me_about.clone().unwrap_or_default(),
                    );
                    model.open.insert("profile-draft".into());
                }),
            ));
    }
    rows = rows.push(action(model, "Add account", Action::AddAccount));
    rows = if app.has_several_accounts() {
        rows.push(action(
            model,
            "Remove this account",
            Action::ShowDialog(Dialog::ConfirmRemoveAccount(app.account().id.clone())),
        ))
    } else {
        rows.push(action(
            model,
            "Unlink this computer",
            Action::ShowDialog(Dialog::ConfirmUnlink),
        ))
    };
    section.block(
        &[
            "Your name",
            "Change profile picture",
            "Unlink this computer",
            "Add account",
            "Remove this account",
        ],
        rows,
    );
    section.finish()
}

pub(super) fn files<'a>(model: &'a Model, query: &str) -> Option<Element<'a>> {
    let app = &model.app;
    let account = app.account();
    let mut section = Section::new(model, query, "Files");
    section.named(
        model.tr("Message archive"),
        account.dirs.archive_db().display().to_string(),
        &["Message archive"],
        action(
            model,
            "Open folder",
            Action::OpenFolder(account.dirs.state.clone()),
        ),
    );
    let custom = &app.settings.download_folder;
    let media = custom
        .clone()
        .unwrap_or_else(|| account.dirs.media_cache_dir());
    let mut downloads = column()
        .push(action(
            model,
            "Open folder",
            Action::OpenFolder(media.clone()),
        ))
        .push(action(model, "Change…", Action::PickDownloadFolder));
    if custom.is_some() {
        downloads = downloads.push(action(
            model,
            "Use default",
            Action::SetDownloadFolder(None),
        ));
    }
    section.named(
        model.tr("Downloads"),
        media.display().to_string(),
        &["Downloads"],
        downloads,
    );
    let stats = app.storage_stats.unwrap_or_default();
    let total = stats.bytes_total();
    let mut storage = column().push(widget::text::heading(model.tr("Storage used")))
        .push_maybe(app.storage_stats.map(|_| widget::text::body(cosmiczap_core::util::bytes(total))))
        .push(widget::button::standard(model.tr("Clear…")).on_press_maybe(
            (total > 0 && !app.storage_clearing).then(|| Action::ShowDialog(Dialog::ConfirmClearMediaCache(account.id.clone())).into()),
        ))
        .push(look::hint(model.tr("Photos, videos, stickers and files {account} downloaded to this computer. Clearing them keeps your messages; attachments download again when you open them.")
            .replace("{account}", &account.display_label(app.locale))));
    if app.storage_stats.is_some() {
        for (label, count, bytes) in [
            ("Images", stats.images, stats.image_bytes),
            ("Videos and GIFs", stats.videos, stats.video_bytes),
            ("Stickers", stats.stickers, stats.sticker_bytes),
            ("Other", stats.other, stats.other_bytes),
        ] {
            if label != "Other" || count > 0 {
                let share = if total == 0 {
                    0.0
                } else {
                    bytes as f32 / total as f32
                };
                storage = storage
                    .push(widget::text::body(model.tr(label)).width(Length::Fill))
                    .push(look::hint(format!(
                        "{count} · {}",
                        cosmiczap_core::util::bytes(bytes)
                    )))
                    .push(widget::progress_bar::determinate_linear(share));
            }
        }
    }
    section.block(
        &[
            "Storage used",
            "Media cache",
            "Images",
            "Videos and GIFs",
            "Stickers",
            "Other",
            "Clear…",
        ],
        storage,
    );
    let log = app.dirs.log_file();
    section.named(
        model.tr("Log"),
        log.display().to_string(),
        &["Log"],
        action(model, "Open", Action::OpenLog(log)),
    );
    section.finish()
}
