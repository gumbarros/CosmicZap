//! Lists of rows of one height that build only the rows in view.

use std::ops::Range;

use cosmic::iced::{Length, widget::scrollable};
use cosmic::widget;

use crate::model::{Element, Model, Scrolled, Task, edit};

/// Rows built beyond each end of the view, so a flick shows no gap.
const SPARE: usize = 6;

pub fn id(name: &'static str) -> widget::Id {
    widget::Id::new(name)
}

/// The rows of `total` that `scrolled` shows, with some to spare.
fn visible(scrolled: Scrolled, row: f32, total: usize) -> Range<usize> {
    // Before the first scroll event the view's height is unknown.
    let height = if scrolled.height > 0.0 {
        scrolled.height
    } else {
        1200.0
    };
    let first = ((scrolled.offset / row) as usize).saturating_sub(SPARE);
    let last = ((scrolled.offset + height) / row).ceil() as usize + SPARE;
    first.min(total)..last.min(total)
}

/// A scrolling list named `name` of `total` rows, each `row` high.
pub fn view<'a>(
    model: &'a Model,
    name: &'static str,
    row: f32,
    total: usize,
    draw: impl Fn(usize) -> Element<'a>,
) -> Element<'a> {
    let scrolled = model.scrolled.get(name).copied().unwrap_or_default();
    let range = visible(scrolled, row, total);
    let mut column = widget::column::with_capacity(range.len() + 2)
        .push(widget::space::vertical().height(Length::Fixed(range.start as f32 * row)));
    let after = (total - range.end) as f32 * row;
    for at in range {
        column = column.push(
            widget::container(draw(at))
                .height(Length::Fixed(row))
                .width(Length::Fill),
        );
    }
    column = column.push(widget::space::vertical().height(Length::Fixed(after)));
    widget::scrollable(column)
        .id(id(name))
        .width(Length::Fill)
        .height(Length::Fill)
        .on_scroll(move |viewport| {
            let now = Scrolled {
                offset: viewport.absolute_offset().y,
                height: viewport.bounds().height,
            };
            edit("scroll", move |model| {
                model.scrolled.insert(name, now);
            })
        })
        .into()
}

/// A column whose rows keep their state by key as others come and go.
///
/// iced's keyed column hands a row the state last kept at its place without
/// checking that it belongs to the same kind of widget, and a row that became
/// another kind, such as a message deleted while drawn, then panics. Each row
/// sits in a plain row of its own, which does check.
pub fn keyed<'a>(rows: Vec<(u64, Element<'a>)>) -> Element<'a> {
    let rows = rows.into_iter().map(|(key, row)| {
        let held = widget::row::with_children(vec![row]).width(Length::Fill);
        (key, Element::from(held))
    });
    cosmic::iced::widget::keyed_column(rows)
        .width(Length::Fill)
        .into()
}

/// Scrolls as little as shows row `at` whole.
pub fn reveal(model: &mut Model, name: &'static str, row: f32, at: usize) -> Task {
    let scrolled = model.scrolled.get(name).copied().unwrap_or_default();
    let top = at as f32 * row;
    let offset = if top < scrolled.offset {
        top
    } else if scrolled.height > 0.0 && top + row > scrolled.offset + scrolled.height {
        top + row - scrolled.height
    } else {
        return Task::none();
    };
    to(model, name, offset)
}

pub fn to(model: &mut Model, name: &'static str, offset: f32) -> Task {
    model.scrolled.entry(name).or_default().offset = offset;
    scrollable::scroll_to(
        id(name),
        scrollable::AbsoluteOffset {
            x: None,
            y: Some(offset),
        },
    )
}

#[cfg(test)]
mod tests {
    use cosmic::iced::core::widget::Tree;

    use super::*;

    /// A row that reads its own state as soon as it is compared.
    fn stateful<'a>() -> Element<'a> {
        cosmic::iced::widget::keyed_column([(0_u64, widget::text("inside").into())]).into()
    }

    fn stateless<'a>() -> Element<'a> {
        widget::row::with_children(vec![widget::text("inside").into()]).into()
    }

    fn redraw(before: Element<'_>, mut after: Element<'_>) {
        let mut state = Tree::new(&before);
        state.diff(after.as_widget_mut());
    }

    #[test]
    #[should_panic(expected = "Downcast on stateless state")]
    fn the_keyed_column_of_iced_panics_when_a_row_changes_kind() {
        // Once this fails, iced checks for itself and `keyed` can go.
        let raw = |row| cosmic::iced::widget::keyed_column([(1_u64, row)]).into();
        redraw(raw(stateless()), raw(stateful()));
    }

    #[test]
    fn a_keyed_row_may_change_kind() {
        redraw(keyed(vec![(1, stateless())]), keyed(vec![(1, stateful())]));
        redraw(keyed(vec![(1, stateful())]), keyed(vec![(1, stateless())]));
    }

    #[test]
    fn keyed_rows_of_different_kinds_may_come_go_and_trade_places() {
        redraw(
            keyed(vec![(1, stateless()), (2, stateful()), (3, stateless())]),
            keyed(vec![(1, stateless()), (3, stateful()), (2, stateful())]),
        );
        redraw(
            keyed(vec![(1, stateless()), (2, stateless()), (3, stateful())]),
            keyed(vec![(4, stateful()), (3, stateful())]),
        );
        redraw(
            keyed(vec![(3, stateless())]),
            keyed(vec![(1, stateful()), (2, stateless()), (3, stateful())]),
        );
    }

    #[test]
    fn only_rows_in_view_are_built() {
        let scrolled = Scrolled {
            offset: 6400.0,
            height: 640.0,
        };
        assert_eq!(visible(scrolled, 64.0, 5000), 94..116);
    }

    #[test]
    fn a_shorter_list_than_the_offset_builds_nothing_past_its_end() {
        let scrolled = Scrolled {
            offset: 6400.0,
            height: 640.0,
        };
        assert_eq!(visible(scrolled, 64.0, 10), 10..10);
        assert_eq!(visible(Scrolled::default(), 64.0, 3), 0..3);
    }
}
