//! Text snippets for search results.
use std::ops::Range;

/// Characters of context kept before a match deep in a long line.
const LEAD: usize = 18;

/// The part of `line` a one-line preview shows, and where the words of
/// `query` sit in it. A match deep in a long line keeps a little context
/// before it behind an ellipsis, so it is not cut off at the end.
pub fn snippet(line: &str, query: &str) -> (String, Vec<Range<usize>>) {
    let found = find_words(line, query);
    let Some(first) = found.first().map(|range| range.start) else {
        return (line.to_owned(), found);
    };
    let before = line[..first].chars().count();
    if before <= LEAD {
        return (line.to_owned(), found);
    }
    // Start at a word within the lead when there is one.
    let skip = before - LEAD;
    let mut start = line
        .char_indices()
        .nth(skip)
        .map_or(first, |(index, _)| index);
    if let Some(space) = line[start..first].find(char::is_whitespace) {
        start += space;
    }
    let kept = line[start..].trim_start();
    let start = line.len() - kept.len();
    let ellipsis = '…'.len_utf8();
    let found = found
        .into_iter()
        .map(|range| range.start - start + ellipsis..range.end - start + ellipsis)
        .collect();
    (format!("…{kept}"), found)
}

/// Where each word of `query` first appears in `text`, ignoring case and
/// accents as `util::search_key` does, as byte ranges of `text` in order,
/// merged where they overlap. Folding can change a letter's length, so
/// `text` is folded once, letter by letter, remembering where each folded
/// byte came from: ß compares as ss, so "WEISS" finds "Weiß", and "voce"
/// finds "Você". Accents written as separate marks stay inside the range.
fn find_words(text: &str, query: &str) -> Vec<Range<usize>> {
    let mut folded = String::with_capacity(text.len());
    // For each byte of `folded`, where its letter starts in `text`.
    let mut origin = Vec::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        if letter.is_ascii() {
            folded.push(letter.to_ascii_lowercase());
        } else {
            folded.push_str(&crate::util::search_key(letter.encode_utf8(&mut [0; 4])));
        }
        origin.resize(folded.len(), at);
    }
    let mut ranges: Vec<Range<usize>> = crate::util::search_terms(query)
        .iter()
        .filter_map(|word| {
            // A match can begin or end inside a letter that folds to several,
            // such as the second s of a ß: "se" in "Straße", "weis" in "Weiß".
            let found = folded.find(word.as_str())?;
            let after = found + word.len();
            let last = origin[after - 1];
            let last_end = last + text[last..].chars().next().map_or(0, char::len_utf8);
            // Letters that fold to nothing, such as separate marks, belong to
            // the letter before them, so the range runs to the next letter
            // that does not.
            let end = origin[after..]
                .iter()
                .copied()
                .find(|&next| next >= last_end)
                .unwrap_or(text.len());
            Some(origin[found]..end)
        })
        .collect();
    ranges.sort_by_key(|range| range.start);
    ranges.dedup_by(|next, kept| {
        let overlap = next.start < kept.end;
        if overlap {
            kept.end = kept.end.max(next.end);
        }
        overlap
    });
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_is_found_in_the_order_of_the_line() {
        let found = |text: &str, query: &str| -> Vec<String> {
            let (shown, found) = snippet(text, query);
            found.into_iter().map(|at| shown[at].to_owned()).collect()
        };
        assert_eq!(
            found("O boleto de MARÇO já foi", "marco boleto"),
            ["boleto", "MARÇO"]
        );
        // Words that overlap are one match.
        assert_eq!(found("ana banana", "ban nana"), ["banana"]);
        assert_eq!(found("The engine", "engine ENGINE"), ["engine"]);
        // Behind an ellipsis, each range still covers its word.
        let line = "We talked for a very long time about everything before the engine failed";
        assert_eq!(found(line, "failed engine"), ["engine", "failed"]);
    }

    #[test]
    fn a_query_starting_with_a_lone_accent_previews_like_one_without() {
        let line = "We talked for a very long time about everything before the engine failed";
        assert_eq!(snippet(line, "\u{301} engine"), snippet(line, "engine"));
    }

    #[test]
    fn a_match_deep_in_a_long_line_keeps_a_little_context() {
        let line = "We talked for a very long time about everything before the engine failed";
        let (shown, found) = snippet(line, "engine");
        let found = found.first().cloned().expect("a match");
        assert!(shown.starts_with('…'), "{shown}");
        assert_eq!(&shown[found.clone()], "engine");
        let lead = shown[..found.start].chars().count();
        assert!(lead <= LEAD + 1, "{lead} characters before the match");
        assert_eq!(shown, "…before the engine failed", "from a word");
        // A match near the start shows the line as it is.
        let (shown, found) = snippet("The engine failed", "engine");
        assert_eq!(shown, "The engine failed");
        assert_eq!(found.first(), Some(&(4..10)));
        // Emoji and right-to-left text keep their characters whole.
        let (shown, found) = snippet("🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉 party 🎉", "party");
        assert_eq!(&shown[found[0].clone()], "party");
        let (shown, found) = snippet("שלום לכולם, היום נדבר הרבה מאוד על המנוע החדש", "המנוע");
        assert_eq!(&shown[found[0].clone()], "המנוע");
    }
}
