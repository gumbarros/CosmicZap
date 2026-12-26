//! Emoji search and grid rows.
use std::collections::HashMap;
use std::sync::LazyLock;

use crate::emoji;

/// An emoji-grid heading or row.
pub enum Row {
    Header(&'static str),
    Emoji {
        first: usize,
        values: Vec<&'static str>,
    },
}

fn group_name(group: emojis::Group) -> &'static str {
    match group {
        emojis::Group::SmileysAndEmotion => "Smileys & Emotion",
        emojis::Group::PeopleAndBody => "People & Body",
        emojis::Group::AnimalsAndNature => "Animals & Nature",
        emojis::Group::FoodAndDrink => "Food & Drink",
        emojis::Group::TravelAndPlaces => "Travel & Places",
        emojis::Group::Activities => "Activities",
        emojis::Group::Objects => "Objects",
        emojis::Group::Symbols => "Symbols",
        emojis::Group::Flags => "Flags",
    }
}

/// What an emoji grid's sections are called in the reader's language. The
/// grid, its tabs, the scroll memory and the keyboard all name a section by
/// its English words, which never change under them; this is where each is
/// said, once for the heading and once for a tab's tooltip.
pub fn section_name(
    locale: crate::i18n::Locale,
    name: &'static str,
) -> std::borrow::Cow<'static, str> {
    use crate::i18n::gettext;
    match name {
        "Recent" => gettext(locale, "Recent"),
        "Frequently Used" => gettext(locale, "Frequently Used"),
        "Nothing matches" => gettext(locale, "Nothing matches"),
        "Smileys & Emotion" => gettext(locale, "Smileys & Emotion"),
        "People & Body" => gettext(locale, "People & Body"),
        "Animals & Nature" => gettext(locale, "Animals & Nature"),
        "Food & Drink" => gettext(locale, "Food & Drink"),
        "Travel & Places" => gettext(locale, "Travel & Places"),
        "Activities" => gettext(locale, "Activities"),
        "Objects" => gettext(locale, "Objects"),
        "Symbols" => gettext(locale, "Symbols"),
        "Flags" => gettext(locale, "Flags"),
        other => other.into(),
    }
}

fn usable_recent(recent: &[String]) -> Vec<&'static str> {
    recent
        .iter()
        .filter_map(|emoji| emoji::lookup(emoji).map(|emoji| emoji.as_str()))
        .collect()
}

/// An emoji's English search keywords from Unicode CLDR, lower case and
/// separated by " | ", or nothing for an emoji CLDR does not annotate.
/// `scripts/update-emoji-keywords.py` regenerates the data.
fn keywords(emoji: &emojis::Emoji) -> &'static str {
    static KEYWORDS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
        // The data names each emoji without its presentation selectors.
        let by_plain: HashMap<&str, &str> =
            include_str!("../../../../assets/emoji/keywords-en.tsv")
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .collect();
        emojis::iter()
            .filter_map(|emoji| {
                let plain = crate::sticker_search::plain(emoji.as_str());
                Some((emoji.as_str(), *by_plain.get(plain.as_str())?))
            })
            .collect()
    });
    KEYWORDS.get(emoji.as_str()).copied().unwrap_or_default()
}

pub fn rows_for(
    query: &str,
    recent: &[String],
    columns: usize,
    recent_label: &'static str,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut next = 0;
    let mut chunk = |rows: &mut Vec<Row>, list: Vec<&'static str>| {
        for part in list.chunks(columns) {
            let first = next;
            next += part.len();
            rows.push(Row::Emoji {
                first,
                values: part.to_vec(),
            });
        }
    };
    if !query.is_empty() {
        // Every word of the query must be in the name, a shortcode or a
        // keyword: CLDR lists the words of a phrase as separate keywords.
        let mut found: Vec<(bool, &'static str)> = emoji::catalogue()
            .filter_map(|emoji| {
                let name = emoji.name().to_lowercase();
                let named = |word: &str| {
                    name.contains(word)
                        || emoji
                            .shortcodes()
                            .any(|code| code.to_lowercase().contains(word))
                };
                let keywords = keywords(emoji);
                let mut words = query.split_whitespace();
                let by_name = words.clone().all(named);
                let found = by_name || words.all(|word| named(word) || keywords.contains(word));
                found.then_some((by_name, emoji.as_str()))
            })
            .collect();
        // Matches by name stay first, in the order they had before keywords.
        found.sort_by_key(|(by_name, _)| !by_name);
        let found: Vec<&'static str> = found.into_iter().map(|(_, emoji)| emoji).collect();
        if found.is_empty() {
            rows.push(Row::Header("Nothing matches"));
        } else {
            chunk(&mut rows, found);
        }
        return rows;
    }
    let recent = usable_recent(recent);
    if !recent.is_empty() {
        rows.push(Row::Header(recent_label));
        chunk(&mut rows, recent);
    }
    for group in emojis::Group::iter() {
        rows.push(Row::Header(group_name(group)));
        chunk(
            &mut rows,
            group
                .emojis()
                .filter(|emoji| emoji::offered(emoji))
                .map(|emoji| emoji.as_str())
                .collect(),
        );
    }
    rows
}

#[cfg(test)]
mod emoji_tests {
    use super::*;

    fn found(query: &str) -> Vec<&'static str> {
        rows_for(query, &[], 8, "Recent")
            .iter()
            .filter_map(|row| match row {
                Row::Emoji { values, .. } => Some(values.as_slice()),
                Row::Header(_) => None,
            })
            .flatten()
            .copied()
            .collect()
    }

    #[test]
    fn search_finds_emoji_by_name_and_shortcode() {
        assert!(found("crab").contains(&"🦀"), "{:?}", found("crab"));
    }

    #[test]
    fn search_finds_emoji_by_keyword_after_those_it_names() {
        // Neither word is in the name or a shortcode of 😂.
        assert!(found("lol").contains(&"😂"));
        assert!(found("funny tear").contains(&"😂"));
        // 🤟 has "love" in its name; 😍, earlier in the list, only as a keyword.
        let love = found("love");
        let at = |emoji| love.iter().position(|found| *found == emoji).unwrap();
        assert!(at("🤟") < at("😍"), "{love:?}");
        assert!(found("zzzz").is_empty());
    }

    /// Every section an emoji grid names is asked for by its own literal, so a
    /// catalog can translate it, and a language without the words keeps the
    /// English. Turkish has "Recent" in its catalog today.
    #[test]
    fn every_emoji_section_is_named_through_gettext() {
        let source = include_str!("picker.rs");
        let named = |name: &str| source.contains(&format!("gettext(locale, \"{name}\")"));
        for label in emojis::Group::iter().map(group_name) {
            assert!(named(label), "{label:?} is not a gettext literal");
        }
        for label in ["Recent", "Nothing matches"] {
            assert!(named(label), "{label:?} is not a gettext literal");
        }
        assert_eq!(
            section_name(crate::i18n::Locale::Turkish, "Recent"),
            "Son kullanılanlar"
        );
        assert_eq!(
            section_name(crate::i18n::Locale::default(), "Flags"),
            "Flags"
        );
    }

    #[test]
    fn nearly_every_emoji_has_keywords() {
        let missing = emoji::catalogue()
            .filter(|emoji| keywords(emoji).is_empty())
            .count();
        assert!(missing < 20, "{missing} emoji without keywords");
    }

    #[test]
    fn empty_query_lists_recent_then_groups() {
        let rows = rows_for("", &["👍".into()], 8, "Frequently Used");
        assert!(matches!(rows.first(), Some(Row::Header("Frequently Used"))));
        assert!(
            rows.iter()
                .any(|row| matches!(row, Row::Header("Smileys & Emotion")))
        );
        assert!(rows.iter().any(|row| matches!(row, Row::Header("Flags"))));
    }

    #[test]
    fn empty_recent_omits_the_recent_header() {
        for recent in [Vec::new(), vec!["not-an-emoji".into()]] {
            let rows = rows_for("", &recent, 8, "Frequently Used");
            assert!(
                !rows.iter().any(|row| matches!(
                    row,
                    Row::Header("Frequently Used") | Row::Header("Recent")
                )),
                "{recent:?}"
            );
            assert!(
                matches!(rows.first(), Some(Row::Header("Smileys & Emotion"))),
                "{recent:?}"
            );
        }
    }
}
