/// A move of the cursor in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Previous,
    Next,
    First,
    Last,
    /// Up by about a page of rows.
    PageUp(usize),
    /// Down by about a page of rows.
    PageDown(usize),
}

/// New index for `step` in a list of `len` items from `current`; None for an
/// empty list. Without a cursor the list starts on its last (newest) item.
pub fn step(current: Option<usize>, len: usize, step: Step) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    // A cursor left past the end by removed items counts from the end.
    let Some(current) = current.map(|index| index.min(last)) else {
        return Some(last);
    };
    Some(match step {
        Step::Previous => current.saturating_sub(1),
        Step::Next => (current + 1).min(last),
        Step::First => 0,
        Step::Last => last,
        Step::PageUp(rows) => current.saturating_sub(rows.max(1)),
        Step::PageDown(rows) => (current + rows.max(1)).min(last),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_clamp_and_handle_empty_lists() {
        assert_eq!(step(None, 0, Step::Next), None);
        assert_eq!(
            step(None, 5, Step::Next),
            Some(4),
            "no cursor starts at the newest"
        );
        assert_eq!(step(Some(0), 5, Step::Previous), Some(0));
        assert_eq!(step(Some(4), 5, Step::Next), Some(4));
        assert_eq!(step(Some(2), 5, Step::First), Some(0));
        assert_eq!(step(Some(2), 5, Step::Last), Some(4));
        assert_eq!(step(Some(4), 5, Step::PageUp(3)), Some(1));
        assert_eq!(step(Some(1), 5, Step::PageDown(10)), Some(4));
        assert_eq!(
            step(Some(9), 5, Step::Previous),
            Some(3),
            "a stale index is clamped first"
        );
    }
}
