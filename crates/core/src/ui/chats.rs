//! Text shown in chat previews.

/// A message's preview on one line. Mirrored, it reads as a right-to-left
/// paragraph whatever its script: a cut English message ends with its
/// ellipsis on the left, beside the badges, as an Arabic one does. The mark
/// after it keeps a whole English message's closing punctuation with its
/// words; a cut line drops that mark, and the ellipsis takes the row's
/// direction. A mark before an English message keeps what opens it, such as
/// the @ of a mention, with its words too.
pub fn preview_words(locale: crate::i18n::Locale, text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !locale.rtl() {
        words
    } else if crate::bidi::starts_left_to_right(&words) {
        format!("\u{200F}\u{200E}{words}\u{200E}")
    } else {
        format!("\u{200F}{words}\u{200E}")
    }
}
