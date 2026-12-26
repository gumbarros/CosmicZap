//! Strong Unicode direction classes for translated text and chat labels.

use icu_properties::{CodePointMapData, props::BidiClass};

/// Whether the first character with a strong direction reads left to right.
pub fn starts_left_to_right(text: &str) -> bool {
    let classes = CodePointMapData::<BidiClass>::new();
    text.chars()
        .find_map(|c| match classes.get(c) {
            BidiClass::LeftToRight => Some(true),
            BidiClass::RightToLeft | BidiClass::ArabicLetter => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// Characters with Unicode bidi class R or AL.
pub fn is_rtl(c: char) -> bool {
    matches!(
        CodePointMapData::<BidiClass>::new().get(c),
        BidiClass::RightToLeft | BidiClass::ArabicLetter
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_strong_direction_uses_unicode_bidi_classes() {
        for text in ["Привет הכלב", "Καλημέρα הכלב", "你好 הכלב", "नमस्ते הכלב"]
        {
            assert!(starts_left_to_right(text), "{text}");
        }
        for text in [
            "× הכלב הגדול",
            "123 הכלב הגדול",
            "١٢٣ הכלב הגדול",
            "َ הכלב הגדול",
        ] {
            assert!(!starts_left_to_right(text), "{text}");
        }
    }
}
