//! Live regions that participate only in the window's accessibility tree.

use cosmic::iced::core::layout::{Layout, Limits, Node};
use cosmic::iced::core::widget::{Tree, tree};
use cosmic::iced::core::{Length, Rectangle, Size, Widget, mouse, renderer};
use cosmic::{Renderer, Theme};
use iced_accessibility::{
    A11yNode, A11yTree, Id,
    accesskit::{Live, Node as AccessibleNode, Rect, Role},
};

use crate::model::{Element, Message};

pub(super) fn view(regions: [(&str, bool); 2]) -> Element<'_> {
    Element::new(LiveRegions(regions))
}

struct LiveRegions<'a>([(&'a str, bool); 2]);

struct RegionIds([Id; 2]);

impl Widget<Message, Theme, Renderer> for LiveRegions<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RegionIds>()
    }

    fn state(&self) -> tree::State {
        // Keep the two AccessKit IDs across redraws of this window.
        tree::State::new(RegionIds(std::array::from_fn(|_| Id::unique())))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, _limits: &Limits) -> Node {
        Node::new(Size::ZERO)
    }

    fn draw(
        &self,
        _tree: &Tree,
        _renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }

    fn a11y_nodes(&self, layout: Layout<'_>, state: &Tree, _cursor: mouse::Cursor) -> A11yTree {
        let ids = &state.state.downcast_ref::<RegionIds>().0;
        let origin = layout.position();
        let (x, y) = (f64::from(origin.x), f64::from(origin.y));
        let roots = ids
            .iter()
            .cloned()
            .zip(self.0)
            .map(|(id, (text, assertive))| {
                let mut node = AccessibleNode::new(Role::Label);
                if !text.is_empty() {
                    node.set_value(text);
                }
                node.set_live(if assertive {
                    Live::Assertive
                } else {
                    Live::Polite
                });
                node.set_bounds(Rect::new(x, y, x + 1.0, y + 1.0));
                A11yNode::new(node, id)
            })
            .collect();
        A11yTree::new(roots, Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_regions_keep_their_identity_when_an_announcement_changes() {
        let blank = view([("", false); 2]);
        let mut state = Tree::new(&blank);
        let node = Node::new(Size::ZERO);
        let layout = Layout::new(&node);
        let before = blank
            .as_widget()
            .a11y_nodes(layout, &state, mouse::Cursor::Unavailable);

        let mut announced = view([("Could not send", true), ("Reconnected", false)]);
        state.diff(announced.as_widget_mut());
        let after = announced
            .as_widget()
            .a11y_nodes(layout, &state, mouse::Cursor::Unavailable);

        assert_eq!(before.root().len(), 2);
        assert_eq!(after.root().len(), 2);
        assert_ne!(after.root()[0].id(), after.root()[1].id());
        for (before, after) in before.root().iter().zip(after.root()) {
            assert_eq!(before.id(), after.id());
            assert_eq!(before.node().value(), None);
        }
        assert_eq!(after.root()[0].node().value(), Some("Could not send"));
        assert_eq!(after.root()[0].node().live(), Some(Live::Assertive));
        assert_eq!(after.root()[1].node().value(), Some("Reconnected"));
        assert_eq!(after.root()[1].node().live(), Some(Live::Polite));
    }
}
