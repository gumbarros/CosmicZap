//! Rules and labels shared by details panes.
use crate::app::App;
use crate::model::MediaTab;

/// The groups `person` shares with us, by name, as `(id, name)`: those whose
/// member list includes them and us. Groups we left are not shared any more,
/// and a locked group stays in the locked folder rather than showing here.
pub fn groups_in_common(app: &App, person: &str) -> Vec<(String, String)> {
    let ours = app.our_ids();
    let mut groups: Vec<(String, String)> = app
        .chats
        .iter()
        .filter(|chat| chat.is_group() && !chat.left && !chat.locked)
        // A member list without us is a group we are out of, however we got
        // out of it.
        .filter(|chat| {
            let has = |id: &str| chat.participants.iter().any(|member| member == id);
            has(person) && ours.iter().copied().any(has)
        })
        .map(|chat| (chat.id.clone(), app.chat_title(chat)))
        .collect();
    groups.sort_by_key(|(_, name)| name.to_lowercase());
    groups
}

/// A tab's label. The words are short, so each carries the context that
/// tells a translator where it sits.
pub fn tab_label(app: &App, tab: MediaTab) -> String {
    match tab {
        MediaTab::Media => crate::i18n::pgettext(app.locale, "info tab", "Media"),
        MediaTab::Docs => crate::i18n::pgettext(app.locale, "info tab", "Docs"),
        MediaTab::Links => crate::i18n::pgettext(app.locale, "info tab", "Links"),
    }
    .into_owned()
}

/// The host an address opens, without a leading `www.`. It is parsed, not
/// sliced, so userinfo such as `bank.example@` cannot pose as the site.
pub fn domain(url: &str) -> String {
    let parsed = reqwest::Url::parse(url)
        .or_else(|_| reqwest::Url::parse(&format!("https://{url}")))
        .ok();
    match parsed.as_ref().and_then(reqwest::Url::host_str) {
        Some(host) => host.trim_start_matches("www.").to_owned(),
        None => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::domain;

    #[test]
    fn a_links_site_drops_the_scheme_the_www_and_the_path() {
        assert_eq!(domain("https://spotifast.rocks/"), "spotifast.rocks");
        assert_eq!(
            domain("https://www.rust-lang.org/learn?x=1"),
            "rust-lang.org"
        );
        assert_eq!(domain("engine.rocks#top"), "engine.rocks");
    }

    #[test]
    fn a_links_site_is_the_host_the_browser_opens_not_its_userinfo() {
        assert_eq!(
            domain("https://bank.example@attacker.example/path"),
            "attacker.example"
        );
        assert_eq!(
            domain("https://user:pass@www.attacker.example:8080/"),
            "attacker.example"
        );
    }

    #[test]
    fn groups_in_common_are_the_groups_we_still_share_by_name() {
        use crate::model::Chat;
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _events) = crate::app::App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        let me = "15550001111@s.whatsapp.net";
        app.me = Some(me.to_owned());
        let ada = "1@s.whatsapp.net";
        let group = |id: &str, name: &str, members: &[&str]| {
            let mut chat = Chat::new(id.into(), name.into());
            chat.group_subject_known = true;
            chat.participants = members.iter().map(|member| (*member).to_owned()).collect();
            chat
        };
        let mut left = group("3@g.us", "Left", &[ada, me]);
        left.left = true;
        let mut locked = group("4@g.us", "Locked", &[ada, me]);
        locked.locked = true;
        app.chats = vec![
            group("1@g.us", "Zeta", &[ada, "2@s.whatsapp.net", me]),
            group("2@g.us", "alpha", &[ada, me]),
            group("5@g.us", "Without Ada", &["2@s.whatsapp.net", me]),
            // A member list without us: Ada is still in it, we are not.
            group("6@g.us", "Removed", &[ada]),
            left,
            locked,
            Chat::new(ada.into(), "Ada".into()),
        ];
        let names: Vec<String> = super::groups_in_common(&app, ada)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        assert_eq!(names, ["alpha", "Zeta"]);
        assert!(super::groups_in_common(&app, "9@s.whatsapp.net").is_empty());
    }
}
