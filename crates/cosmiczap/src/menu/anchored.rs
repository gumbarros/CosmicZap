//! A context menu that opens under the pointer inside a scrolled list.
//!
//! libcosmic's `context_menu` remembers the click in the coordinates of the
//! scrolled content and draws the menu there in the window, so in a list
//! scrolled by a thousand pixels the menu opens a thousand pixels away. Here
//! the menu wraps an empty widget as large as the content, and only ever sees
//! window coordinates.

use cosmic::iced::core::layout::{Layout, Limits, Node};
use cosmic::iced::core::widget::{Operation, Tree, tree};
use cosmic::iced::core::{
    Clipboard, Event, Length, Point, Rectangle, Shell, Size, Vector, Widget, clipboard, mouse,
    overlay, renderer,
};
use cosmic::{Renderer, Theme};

use crate::model::{Element, Message};

pub struct Anchored<'a> {
    content: Element<'a>,
    menu: Element<'static>,
}

impl<'a> Anchored<'a> {
    pub fn new(
        content: Element<'a>,
        items: Option<Vec<cosmic::widget::menu::Tree<Message>>>,
    ) -> Self {
        let blank = cosmic::widget::space()
            .width(Length::Fill)
            .height(Length::Fill);
        Self {
            content,
            menu: cosmic::widget::context_menu(blank, items).into(),
        }
    }
}

#[derive(Default)]
struct State {
    /// The menu's empty widget, as large as the content.
    blank: Node,
    /// How far the lists around the content move it, as the last overlay pass
    /// told.
    shift: Vector,
}

impl Widget<Message, Theme, Renderer> for Anchored<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content), Tree::new(&self.menu)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut [self.content.as_widget_mut(), self.menu.as_widget_mut()]);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        tree.state.downcast_mut::<State>().blank = self.menu.as_widget_mut().layout(
            &mut tree.children[1],
            renderer,
            &Limits::new(Size::ZERO, node.size()),
        );
        node
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        // Something inside has a menu of its own.
        if shell.is_event_captured()
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right))
            )
        {
            return;
        }
        // A click on a part scrolled out of sight is not a click on this.
        if !cursor.is_over(*viewport)
            && matches!(event, Event::Mouse(mouse::Event::ButtonReleased(_)))
        {
            return;
        }
        let state = tree.state.downcast_ref::<State>();
        let place = layout.position() - Point::ORIGIN + state.shift;
        self.menu.as_widget_mut().update(
            &mut tree.children[1],
            event,
            Layout::with_offset(place, &state.blank),
            cursor + state.shift,
            renderer,
            clipboard,
            shell,
            &(*viewport + state.shift),
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        state.shift = translation;
        let state: &'b State = state;
        let place = layout.position() - Point::ORIGIN + translation;
        let [content, menu] = tree.children.as_mut_slice() else {
            return None;
        };
        let content =
            self.content
                .as_widget_mut()
                .overlay(content, layout, renderer, viewport, translation);
        let menu = self.menu.as_widget_mut().overlay(
            menu,
            Layout::with_offset(place, &state.blank),
            renderer,
            viewport,
            Vector::ZERO,
        );
        match (content, menu) {
            (Some(content), Some(menu)) => {
                Some(overlay::Group::with_children(vec![content, menu]).overlay())
            }
            (content, menu) => content.or(menu),
        }
    }

    fn a11y_nodes(
        &self,
        layout: Layout<'_>,
        tree: &Tree,
        cursor: mouse::Cursor,
    ) -> iced_accessibility::A11yTree {
        self.content
            .as_widget()
            .a11y_nodes(layout, &tree.children[0], cursor)
    }

    fn drag_destinations(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        rectangles: &mut clipboard::DndDestinationRectangles,
    ) {
        self.content
            .as_widget()
            .drag_destinations(&tree.children[0], layout, renderer, rectangles);
    }
}

impl<'a> From<Anchored<'a>> for Element<'a> {
    fn from(widget: Anchored<'a>) -> Self {
        Self::new(widget)
    }
}
