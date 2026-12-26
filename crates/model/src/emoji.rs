//! Bundled emoji, picker entries, and emoji-only message detection.

use unicode_segmentation::UnicodeSegmentation as _;

/// The shipped Noto Color Emoji font.
pub const BUNDLED: &[u8] = include_bytes!("../../../assets/fonts/NotoColorEmoji.ttf");

/// The newest emoji version the bundled font draws in full (Noto Color
/// Emoji 2.057 has Emoji 18.0). Raise it with the font: a test checks that
/// the font draws every emoji up to it.
const BUNDLED_VERSION: emojis::EmojiVersion = emojis::EmojiVersion::new(18, 0);

/// Whether CosmicZap offers this emoji in its pickers and completions. The
/// catalogue only includes emoji from versions covered by the bundled font.
pub fn offered(emoji: &emojis::Emoji) -> bool {
    emoji.emoji_version() <= BUNDLED_VERSION
}

/// Every emoji CosmicZap offers, in the `emojis` list's order.
pub fn catalogue() -> impl Iterator<Item = &'static emojis::Emoji> + Clone {
    emojis::iter().filter(|emoji| offered(emoji))
}

/// The emoji `text` names, when CosmicZap offers it: what a saved recent or
/// frequent emoji is checked against before a picker shows it.
pub fn lookup(text: &str) -> Option<&'static emojis::Emoji> {
    emojis::get(text).filter(|emoji| offered(emoji))
}

/// Whether the bundled colour emoji face can be read.
pub fn available() -> bool {
    skrifa::FontRef::new(BUNDLED).is_ok()
}

/// How many emoji a message holds when all other grapheme clusters are spaces.
pub fn only_emoji(text: &str) -> Option<usize> {
    let mut count = 0;
    for cluster in text.graphemes(true) {
        if is_emoji(cluster) {
            count += 1;
        } else if !cluster.trim().is_empty() {
            return None;
        }
    }
    (count > 0).then_some(count)
}

// Presentation rules adapted from fastframe-emoji v0.20.0 by Carmine Paolino.
// MIT license in theme/palettes/LICENSE.
/// Whether a grapheme cluster is drawn as an emoji picture.
#[must_use]
fn is_emoji(cluster: &str) -> bool {
    let Some(first) = cluster.chars().next() else {
        return false;
    };
    if (first as u32) < 0xA9 {
        // Digits, `#`, and `*` are emoji only in keycap sequences.
        return cluster.contains('\u{20E3}');
    }
    if is_presentation(first) {
        return true;
    }
    // Variation selectors, emoji modifiers, and joiners can request emoji
    // presentation. Writing systems that use joiners stay text.
    let capable = matches!(first, '\u{A9}' | '\u{AE}')
        || ('\u{2000}'..='\u{33FF}').contains(&first)
        || ('\u{1F000}'..='\u{1FAFF}').contains(&first);
    capable
        && cluster
            .chars()
            .any(|c| matches!(c, '\u{FE0F}' | '\u{20E3}' | '\u{200D}') || is_skin_tone(c))
}

fn is_skin_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// Characters with default emoji presentation in Unicode data.
fn is_presentation(c: char) -> bool {
    let code = c as u32;
    if (0x1F000..=0x1FAFF).contains(&code) {
        return !matches!(
            code,
            0x1F170 | 0x1F171 | 0x1F17E | 0x1F17F | 0x1F202 | 0x1F237
        );
    }
    matches!(
        code,
        0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE | 0x2614 | 0x2615
            | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA | 0x26AB | 0x26BD | 0x26BE
            | 0x26C4 | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2 | 0x26F3 | 0x26F5 | 0x26FA
            | 0x26FD | 0x2705 | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755
            | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C | 0x2B50 | 0x2B55
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_font_is_readable() {
        use skrifa::raw::TableProvider as _;
        let font = skrifa::FontRef::new(BUNDLED).unwrap();
        assert!(font.cbdt().is_ok());
        assert!(available());
    }

    #[test]
    fn the_newest_emoji_are_offered() {
        let newest = lookup("\u{1FAEB}").expect("an Emoji 18.0 face is offered");
        assert_eq!(newest.emoji_version(), BUNDLED_VERSION);
        assert!(lookup("not an emoji").is_none());
    }

    #[test]
    fn emoji_only_messages_are_counted() {
        assert_eq!(only_emoji("😂"), Some(1));
        assert_eq!(only_emoji("😂 🙏"), Some(2));
        assert_eq!(only_emoji("👨‍👩‍👧 1️⃣ 🇳🇱 👍🏽"), Some(4));
        assert_eq!(only_emoji("ok 😂"), None);
        assert_eq!(only_emoji("1"), None);
        assert_eq!(only_emoji(" "), None);
    }
}
