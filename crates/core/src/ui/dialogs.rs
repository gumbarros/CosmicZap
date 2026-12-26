//! Shared choice and warning text for dialogs.
use crate::app::App;

/// The people New chat and New call offer, by name: the contacts and the
/// one-to-one chats, without ourselves or a locked chat, matching `needle`
/// (a `search_key`) by name or number.
pub fn contact_choices(app: &App, needle: &str) -> Vec<String> {
    people(app, needle, |_, chat| !chat.is_some_and(|chat| chat.locked))
}

/// The people Send contact offers: saved contacts, and people with an unlocked
/// one-to-one chat. A chat lock hides the conversation, not an address-book
/// entry, and someone only seen in a group is not offered.
pub fn shareable_contacts(app: &App, needle: &str) -> Vec<String> {
    people(app, needle, |contact, chat| {
        chat.is_some_and(|chat| !chat.locked)
            || contact
                .and_then(|contact| contact.full_name.as_deref())
                .is_some_and(|name| !name.is_empty())
    })
}

/// The contacts and one-to-one chats with a phone number, without ourselves,
/// that `offered` accepts and `needle` matches, by name.
fn people(
    app: &App,
    needle: &str,
    offered: impl Fn(Option<&crate::model::Contact>, Option<&crate::model::Chat>) -> bool,
) -> Vec<String> {
    use std::collections::HashMap;

    let number = number_query(needle);
    let me = app.me.as_deref();
    let chats: HashMap<&str, &crate::model::Chat> = app
        .chats
        .iter()
        .map(|chat| (chat.id.as_str(), chat))
        .collect();
    let mut choices: Vec<(String, String)> = Vec::new();
    let mut consider =
        |id: &str, contact: Option<&crate::model::Contact>, chat: Option<&crate::model::Chat>| {
            if crate::model::phone_of(id).is_none() || me == Some(id) {
                return;
            }
            if !offered(contact, chat) {
                return;
            }
            let display = contact
                .and_then(|contact| contact.full_name.as_deref())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    contact
                        .and_then(|contact| contact.push_name.as_deref())
                        .filter(|name| !name.is_empty())
                        .map(|name| format!("~{name}"))
                })
                .or_else(|| {
                    chat.filter(|chat| {
                        !chat.name.is_empty() && !crate::model::is_number_only(&chat.name)
                    })
                    .map(|chat| chat.name.clone())
                });
            let phone = crate::model::phone_of(id).unwrap_or_default();
            let key = match &display {
                Some(name) => app.folded_key(name),
                None => format!("+{phone}"),
            };
            if !needle.is_empty() {
                let named = display
                    .as_ref()
                    .is_some_and(|_| crate::util::search_matches(&key, needle));
                let matched_phone = if display.is_some() {
                    phone.contains(needle)
                } else {
                    phone_fallback_matches(app, phone, needle)
                } || number
                    .as_deref()
                    .is_some_and(|digits| phone.contains(digits));
                if !named && !matched_phone {
                    return;
                }
            }
            choices.push((key, id.to_owned()));
        };
    for contact in app.contacts.values() {
        consider(
            &contact.id,
            Some(contact),
            chats.get(contact.id.as_str()).copied(),
        );
    }
    for chat in &app.chats {
        if chat.kind == crate::model::ChatKind::Direct && !app.contacts.contains_key(&chat.id) {
            consider(&chat.id, None, Some(chat));
        }
    }
    choices.sort_by(|a, b| a.0.cmp(&b.0));
    choices.into_iter().map(|(_, id)| id).collect()
}

/// Whether an unnamed phone contact matches `needle` by its displayed number.
/// Digit queries need no formatting; a formatted query formats only numbers
/// whose raw digits contain its digit words in order.
fn phone_fallback_matches(app: &App, phone: &str, needle: &str) -> bool {
    if phone.contains(needle) || needle == "+" {
        return true;
    }
    if !needle
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace() || c.is_ascii_punctuation())
    {
        return false;
    }
    let mut rest = phone;
    for part in needle.split(|c: char| c.is_whitespace() || c.is_ascii_punctuation()) {
        if part.is_empty() {
            continue;
        }
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    let formatted = crate::util::phone(phone);
    app.name_matches(&formatted, needle)
}

/// The digits of a query written as a phone number, such as `+55 (11) 9000-0000`.
/// `None` when it has no digit or has anything a number is not written with.
fn number_query(needle: &str) -> Option<String> {
    let written_as_number = needle
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace() || "+-().".contains(c));
    let digits: String = needle.chars().filter(char::is_ascii_digit).collect();
    (written_as_number && !digits.is_empty()).then_some(digits)
}

/// Uses the model's send permissions to reject unavailable forwarding
/// destinations. Locked chats stay out of the picker, which would otherwise
/// list them outside the locked folder.
pub fn forwardable(chat: &crate::model::Chat) -> bool {
    chat.can_send() && !chat.locked
}

/// What a call says while a proxy is set, before it is placed, before a
/// call link is joined, and while it rings. The literal stays inside
/// `gettext` so the catalogs pick it up.
pub fn proxy_skipped_by_calls(locale: crate::i18n::Locale) -> String {
    crate::i18n::gettext(
        locale,
        "Calls don't use your proxy. WhatsApp's call servers will see this computer's address.",
    )
    .into_owned()
}

#[cfg(test)]
mod tests {
    use crate::model::{Chat, ChatKind};

    /// New chat's people come filtered by the search key worked out once per
    /// name, and sorted by it: case and accents neither hide nor reorder.
    #[test]
    fn new_chat_choices_match_and_sort_by_their_search_key() {
        let root = tempfile::tempdir().unwrap();
        let mut app = crate::app::App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        )
        .0;
        for (number, name) in [
            ("491500000001", "Zoe"),
            ("491500000002", "émile"),
            ("491500000003", "Ada"),
            ("491500000004", "Eva"),
        ] {
            let id = format!("{number}@s.whatsapp.net");
            app.contacts.insert(
                id.clone(),
                crate::model::Contact {
                    id,
                    full_name: Some(name.into()),
                    ..Default::default()
                },
            );
        }
        let names = |needle: &str| -> Vec<String> {
            super::contact_choices(&app, &crate::util::search_key(needle))
                .into_iter()
                .filter_map(|id| app.contacts[&id].full_name.clone())
                .collect()
        };
        assert_eq!(names(""), ["Ada", "émile", "Eva", "Zoe"]);
        assert_eq!(names("E"), ["émile", "Eva", "Zoe"]);
        assert_eq!(names("EMI"), ["émile"]);
        assert_eq!(names("4915000000"), ["Ada", "émile", "Eva", "Zoe"]);
    }

    #[test]
    fn contact_choices_list_named_chats_and_contacts_once_without_locked_ones() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _events) = crate::app::App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        app.me = Some("490000000000@s.whatsapp.net".into());
        let ada = "491700000001@s.whatsapp.net";
        app.contacts.insert(
            ada.into(),
            crate::model::Contact {
                id: ada.into(),
                full_name: Some("Débora".into()),
                ..Default::default()
            },
        );
        let chat = "491700000003@s.whatsapp.net";
        app.chats.push(Chat::new(chat.into(), "Chat Name".into()));
        let mut locked = Chat::new("491700000002@s.whatsapp.net".into(), "Locked".into());
        locked.locked = true;
        app.chats.push(locked);
        let phone = "5511999999999@s.whatsapp.net";
        app.chats.push(Chat::new(phone.into(), String::new()));

        let search = |app: &crate::app::App, query: &str| {
            super::contact_choices(app, &crate::util::search_key(query))
        };
        assert_eq!(search(&app, ""), [phone, chat, ada]);
        assert_eq!(search(&app, "chat"), [chat]);
        assert_eq!(search(&app, "debora"), [ada]);
        assert_eq!(search(&app, "55119999"), [phone]);
        let italian = "393331234567@s.whatsapp.net";
        app.contacts.insert(
            italian.into(),
            crate::model::Contact {
                id: italian.into(),
                ..Default::default()
            },
        );
        assert_eq!(search(&app, "333 123"), [italian]);
        assert_eq!(search(&app, "333.123"), [italian]);
    }

    /// Frame cost of the member picker's contact list over a busy account:
    /// `cargo test --release contact_choices_frame_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark"]
    fn contact_choices_frame_cost() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _events) = crate::app::App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        for index in 0..3_000 {
            let id = format!("5527{index:09}@s.whatsapp.net");
            app.contacts.insert(
                id.clone(),
                crate::model::Contact {
                    id,
                    full_name: Some(format!("Contato Simões {index}")),
                    ..Default::default()
                },
            );
        }
        for index in 0..3_000 {
            app.chats.push(Chat::new(
                format!("55119{index:08}@s.whatsapp.net"),
                format!("Chat {index}"),
            ));
        }
        let mut times = Vec::new();
        for _ in 0..10 {
            let start = std::time::Instant::now();
            let choices = super::contact_choices(&app, "simo");
            std::hint::black_box(choices);
            times.push(start.elapsed());
        }
        eprintln!("contact choices frames: {times:?}");
    }

    #[test]
    fn locked_chats_are_not_forward_destinations() {
        let mut chat = Chat::new("1@s.whatsapp.net".into(), "Ada".into());
        chat.locked = true;

        assert!(!super::forwardable(&chat));

        chat.locked = false;
        assert!(super::forwardable(&chat));

        chat.kind = ChatKind::Broadcast;
        assert!(!super::forwardable(&chat));
    }
}
