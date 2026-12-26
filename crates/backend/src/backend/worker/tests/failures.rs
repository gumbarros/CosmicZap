//! Failures said in the worker's language.

use super::*;

/// Whether a source holds only tests: a `tests` or `*_tests` module,
/// or a file inside its folder.
fn is_test_source(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}

/// The worker's sources without its test files, for the tests that read
/// them. Line ends are `\n`, whatever the checkout holds.
fn shipped_worker_source() -> String {
    let backend = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/backend");
    let mut source = std::fs::read_to_string(backend.join("worker.rs")).expect("a source");
    let mut folders = vec![backend.join("worker")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the worker's sources") {
            let path = entry.expect("an entry").path();
            if is_test_source(&path) {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                source.push_str(&std::fs::read_to_string(&path).expect("a source"));
            }
        }
    }
    source.replace("\r\n", "\n")
}

/// The worker keeps a language the interface sends it later, for the
/// words it shows on its own: toasts, file dialog titles and failure
/// texts. It starts in the interface's language (`Backend::spawn`).
#[tokio::test]
async fn the_worker_keeps_the_interface_language() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    assert_eq!(worker.locale, crate::i18n::Locale::default());
    worker
        .handle_command(Command::SetLocale(crate::i18n::Locale::Dutch))
        .await;
    assert_eq!(worker.locale, crate::i18n::Locale::Dutch);
}

/// A toast is said in the language the worker keeps, which is the
/// interface's. No catalog has these sentences yet, so the lookup
/// answers English until one has them.
#[tokio::test]
async fn a_toast_is_said_in_the_workers_language() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.locale = crate::i18n::Locale::Dutch;
    worker
        .handle_command(Command::PairWithPhone("+12025550123".to_owned()))
        .await;
    let said: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            crate::i18n::gettext(crate::i18n::Locale::Dutch, "Not connected to WhatsApp yet")
                .into_owned()
        ]
    );
}

/// What the picture editor reports of a picture, read or written, is
/// said in the worker's language before it reaches the window, where it
/// is shown as it comes: through the words a sticker's failure goes
/// through, and anything else passed on as it was.
#[test]
fn a_picture_edit_s_failure_is_said_in_the_workers_language() {
    let source = shipped_worker_source();
    for arm in [
        "Command::PictureInspected { target, result } => {",
        "Command::PictureEdited { target, result } => {",
    ] {
        let said = source
            .split(arm)
            .nth(1)
            .and_then(|rest| rest.split("\n            }\n").next())
            .unwrap_or_default();
        assert!(
            said.contains("sticker_failure(self.locale, &error)"),
            "{arm} does not say the failure in the worker's language: {said}"
        );
    }
    let locale = crate::i18n::Locale::Dutch;
    let written = "This picture could not be read: not an image";
    assert_eq!(
        sticker_failure(locale, written),
        crate::i18n::gettext(locale, "This picture could not be read: {error}")
            .replace("{error}", "not an image")
    );
    assert_eq!(sticker_failure(locale, "not an image"), "not an image");
}

/// Every toast the worker writes itself is asked for in its language
/// where it is written, so extraction finds it: no catalog translates
/// these yet, and the template is regenerated on main. Not these: an
/// error passed on as WhatsApp wrote it, a sentence asked for on the line
/// above or inside a helper that takes the language, and the sentences
/// the window translates where it receives them (`App`'s `Event::Error`
/// arm).
#[test]
fn every_toast_the_worker_writes_is_asked_for_in_its_language() {
    const PASSED_ON: [&str; 15] = [
        // An error passed on as WhatsApp wrote it.
        "error",
        "error.to_string()",
        "error.clone()",
        // Asked for on the line above, or inside a helper that takes the language.
        "saved_words",
        "failure_text(self.locale,&error)",
        "sticker_failure(self.locale,&error)",
        "group_edit_refusal_text(self.locale)",
        "group_refusal_text(self.locale,&refusal)",
        // The window translates these where it receives them.
        "\"This chat already has three pinned messages\".to_owned()",
        "calls::CALL_LINKS_OFF.to_owned()",
        "\"Unblock this contact to call them.\".into()",
        "\"Unblock this contact to send messages.\".into()",
        "\"Only admins can change disappearing messages.\".to_owned()",
        "\"Connect to WhatsApp to change disappearing messages.\".to_owned()",
        "\"Could not change disappearing messages.\".to_owned()",
    ];

    /// The index of the parenthesis closing the one at `open`, skipping
    /// string literals.
    fn closing(text: &str, open: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let (mut depth, mut at) = (0usize, open);
        while at < bytes.len() {
            match bytes[at] {
                b'"' => {
                    at += 1;
                    while at < bytes.len() && bytes[at] != b'"' {
                        at += if bytes[at] == b'\\' { 2 } else { 1 };
                    }
                }
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(at);
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// The same text with the whitespace outside its string literals gone,
    /// so line breaks do not matter.
    fn squeezed(text: &str) -> String {
        let (mut out, mut quoted) = (String::new(), false);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => quoted = !quoted,
                '\\' if quoted => out.extend(chars.next()),
                c if quoted || !c.is_whitespace() => {}
                _ => continue,
            }
            out.push(c);
        }
        out
    }

    /// Each toast of `source`'s shipped part (before its first test
    /// module) that is neither asked for here nor passed on, with its line.
    fn shown_as_is(source: &str, passed_on: &[&str]) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let lines: Vec<&str> = source.lines().collect();
        // `#[cfg(test)]` over `mod x {` starts the tests; a `mod x;` does not.
        let cut = lines
            .windows(2)
            .position(|pair| {
                pair[0].trim_end() == "#[cfg(test)]"
                    && pair[1].trim().starts_with("mod ")
                    && pair[1].trim_end().ends_with('{')
            })
            .map_or(source.len(), |index| {
                lines[..index].iter().map(|line| line.len() + 1).sum()
            });
        let shipped = &source[..cut];
        let mut bare = Vec::new();
        for head in ["Event::Error(", "Event::Info("] {
            let mut from = 0;
            while let Some(found) = shipped[from..].find(head) {
                let open = from + found + head.len() - 1;
                from = open + 1;
                // A comment may name the call.
                let line_start = shipped[..open].rfind('\n').map_or(0, |n| n + 1);
                let Some(close) = closing(shipped, open) else {
                    continue;
                };
                let argument = squeezed(&shipped[open + 1..close]);
                let argument = argument.trim_end_matches(',');
                let commented = shipped[line_start..open].contains("//");
                if !commented && !argument.contains("gettext(") && !passed_on.contains(&argument) {
                    let line = shipped[..open].matches('\n').count() + 1;
                    bare.push(format!("{line}: {argument}"));
                }
            }
        }
        bare
    }

    let mut folders = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/backend"
    ))];
    let mut bare = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the backend's sources") {
            let path = entry.expect("an entry").path();
            if is_test_source(&path) {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("a source");
                bare.extend(
                    shown_as_is(&source, &PASSED_ON)
                        .into_iter()
                        .map(|said| format!("{}: {said}", path.display())),
                );
            }
        }
    }
    assert!(
        bare.is_empty(),
        "toasts handed over as they are written:\n{}",
        bare.join("\n")
    );
}

/// A download's or a send's own failure is said in the worker's language
/// on its way to the window, and what WhatsApp or the system wrote is
/// passed on as it came.
#[test]
fn a_failures_own_words_are_said_in_the_workers_language() {
    let (worker, _events, _, _) = receipt_tests::worker();
    assert_eq!(
        failure_text(worker.locale, "Download timed out"),
        crate::i18n::gettext(worker.locale, "Download timed out")
    );
    assert_eq!(
        failure_text(worker.locale, ATTACHMENT_LIMIT_ERROR),
        crate::i18n::gettext(
            worker.locale,
            "This attachment is larger than the 64 MiB automatic download limit"
        )
    );
    let written = "No such file or directory (os error 2)";
    assert_eq!(failure_text(worker.locale, written), written);
}

/// An invite link's failure names its kind, never WhatsApp's words, and
/// names it in the worker's language.
#[test]
fn an_invite_links_failure_names_its_kind_in_the_workers_language() {
    let locale = crate::i18n::Locale::Dutch;
    let cases = [
        (
            "code=401, text='not-authorized'",
            "This link was reset or you are not allowed to join.",
        ),
        (
            "item-not-found",
            "This invite link is invalid or has been reset.",
        ),
        ("code=410, text='gone'", "This invite link has expired."),
        (
            "code=409, text='conflict'",
            "You are already in this group.",
        ),
        ("code=406, text='full'", "This group is full."),
        (
            "code=500, text='server error'",
            "WhatsApp could not open this invite link. Try again later.",
        ),
    ];
    for (written, said) in cases {
        assert_eq!(
            invite_error(locale, written),
            crate::i18n::gettext(locale, said),
            "{written}"
        );
    }
}

/// A poll refused before it is sent says why in the worker's language.
#[tokio::test]
async fn a_poll_refused_before_it_is_sent_says_why_in_the_workers_language() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.locale = crate::i18n::Locale::Dutch;
    worker
        .handle_command(Command::CreatePoll {
            chat: "120363000000000001@g.us".into(),
            draft: crate::model::PollDraft {
                question: "Where?".into(),
                options: vec!["Here".into(), "There".into()],
                multiple: false,
            },
        })
        .await;
    let said: Vec<Option<String>> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::PollCreated { error, .. } => Some(error),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [Some(
            crate::i18n::gettext(crate::i18n::Locale::Dutch, "Not connected to WhatsApp")
                .into_owned()
        )]
    );
}

/// A reason a deep helper writes is said in the worker's language, whole
/// or around the system's words, and each link of a failure's chain on
/// its own. Anything else is passed on as it came.
#[test]
fn a_deep_helpers_reason_is_said_in_the_workers_language() {
    let locale = crate::i18n::Locale::Dutch;
    assert_eq!(
        sticker_failure(locale, "A pack needs a name"),
        crate::i18n::gettext(locale, "A pack needs a name")
    );
    assert_eq!(
        sticker_failure(locale, "Could not open the file: access denied"),
        crate::i18n::gettext(locale, "Could not open the file: {error}")
            .replace("{error}", "access denied")
    );
    assert_eq!(sticker_failure(locale, "access denied"), "access denied");
    let error = anyhow::Error::new(std::io::Error::other("locked"))
        .context("Unlock your OS keyring and restart CosmicZap")
        .context("The OS keyring could not open CosmicZap's archive key");
    assert_eq!(
        archive_failure(locale, &error),
        [
            crate::i18n::gettext(
                locale,
                "The OS keyring could not open CosmicZap's archive key",
            )
            .into_owned(),
            crate::i18n::gettext(locale, "Unlock your OS keyring and restart CosmicZap")
                .into_owned(),
            "locked".to_owned(),
        ]
        .join(": ")
    );
}

/// Every sentence the archive, the keyring and the sticker and picture
/// helpers write is one the worker says in its language where it reaches
/// the window: they name their reasons in English, and a new one fails
/// here until the worker knows it.
#[test]
fn every_reason_a_deep_helper_writes_is_said_in_the_workers_language() {
    /// The string literals of a source's shipped part: comments,
    /// constants and byte strings left out.
    fn literals(source: &str) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let lines: Vec<&str> = source.lines().collect();
        let cut = lines
            .windows(2)
            .position(|pair| {
                pair[0].trim_end() == "#[cfg(test)]"
                    && pair[1].trim().starts_with("mod ")
                    && pair[1].trim_end().ends_with('{')
            })
            .map_or(source.len(), |index| {
                lines[..index].iter().map(|line| line.len() + 1).sum()
            });
        let (mut found, mut literal, mut open, mut skipped) =
            (Vec::new(), String::new(), false, false);
        for line in source[..cut].lines() {
            let constant = line.trim_start().starts_with("const ");
            let mut previous = ' ';
            let mut chars = line.chars().peekable();
            while let Some(c) = chars.next() {
                if open {
                    match c {
                        '\\' => literal.extend(chars.next()),
                        '"' => {
                            open = false;
                            if skipped {
                                skipped = false;
                                literal.clear();
                            } else {
                                found.push(std::mem::take(&mut literal));
                            }
                        }
                        _ => literal.push(c),
                    }
                } else if c == '"' {
                    open = true;
                    skipped = previous == 'b' || constant;
                } else if c == '/' && chars.peek() == Some(&'/') {
                    break;
                }
                previous = c;
            }
        }
        found
    }

    const SQL: [&str; 12] = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "PRAGMA", "ATTACH", "DETACH", "WITH",
        "DROP", "ALTER", "BEGIN",
    ];
    // Only logged by the worker, so never shown.
    const ONLY_LOGGED: [&str; 1] = ["Only packs made in CosmicZap can change"];
    let said = shipped_worker_source();
    for source in [
        include_str!("../../../../../archive/src/archive/encryption.rs"),
        include_str!("../../sticker_import.rs"),
        include_str!("../../sticker_maker.rs"),
        include_str!("../../../../../../crates/engine/src/picture_edit.rs"),
        include_str!("../../sticker_store.rs"),
    ] {
        for literal in literals(source) {
            let text = literal.trim();
            let sentence = text.contains(' ')
                && (text.starts_with(|c: char| c.is_uppercase()) || text.contains("{error}"))
                && !SQL.iter().any(|word| text.starts_with(word))
                && !ONLY_LOGGED.contains(&text);
            if !sentence {
                continue;
            }
            let start = text.split("{error}").next().unwrap();
            assert!(
                said.contains(&format!("\"{start}")),
                "not said in the interface's language: {text}"
            );
        }
    }
}
