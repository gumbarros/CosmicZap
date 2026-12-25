//! Context and drop-down menus. Items carry whole messages, so a menu can do
//! anything a button can.

mod anchored;

use cosmic::iced::{Alignment, Length};
use cosmic::theme;
use cosmic::widget::{self, icon, menu::Tree};

use crate::model::{Element, Message};

pub enum Item {
    Do {
        label: String,
        icon: Option<&'static str>,
        /// `Some` keeps a column for the check mark.
        checked: Option<bool>,
        press: Option<Message>,
    },
    Folder(String, Vec<Item>),
    Divider,
}

/// An item that does something.
pub fn item(label: impl Into<String>, icon: &'static str, press: impl Into<Message>) -> Item {
    Item::Do {
        label: label.into(),
        icon: Some(icon),
        checked: None,
        press: Some(press.into()),
    }
}

/// An item shown with why it cannot be used, so the reader learns it exists.
pub fn disabled(label: impl Into<String>, icon: &'static str) -> Item {
    Item::Do {
        label: label.into(),
        icon: Some(icon),
        checked: None,
        press: None,
    }
}

/// An item with a check mark, for a choice.
pub fn choice(label: impl Into<String>, checked: bool, press: impl Into<Message>) -> Item {
    Item::Do {
        label: label.into(),
        icon: None,
        checked: Some(checked),
        press: Some(press.into()),
    }
}

fn row(children: Vec<Element<'static>>) -> widget::Button<'static, Message> {
    widget::button::custom(
        widget::row::with_children(children)
            .spacing(8)
            .align_y(Alignment::Center)
            .height(Length::Fill)
            .width(Length::Fill),
    )
    .height(Length::Fixed(34.0))
    .padding([4, 14])
    .width(Length::Fill)
}

fn tree(item: Item) -> Tree<Message> {
    match item {
        Item::Divider => Tree::from(Element::from(widget::divider::horizontal::light())),
        Item::Folder(label, items) => Tree::with_children(
            Element::from(
                row(vec![
                    widget::text::body(label).width(Length::Fill).into(),
                    icon::from_name("pan-end-symbolic").size(16).icon().into(),
                ])
                .class(theme::Button::MenuFolder),
            ),
            items.into_iter().map(tree).collect(),
        ),
        Item::Do {
            label,
            icon: name,
            checked,
            press,
        } => {
            let mut children: Vec<Element<'static>> = Vec::new();
            if let Some(checked) = checked {
                children.push(if checked {
                    icon::from_name("object-select-symbolic")
                        .size(16)
                        .icon()
                        .into()
                } else {
                    widget::space::horizontal()
                        .width(Length::Fixed(16.0))
                        .into()
                });
            }
            if let Some(name) = name {
                children.push(crate::look::symbol(name, 16));
            }
            children.push(widget::text::body(label.clone()).width(Length::Fill).into());
            Tree::from(Element::from(
                row(children)
                    .class(theme::Button::MenuItem)
                    .name(label)
                    .on_press_maybe(press),
            ))
        }
    }
}

/// Opens `items` on a right click of `content`.
pub fn context<'a>(content: impl Into<Element<'a>>, items: Vec<Item>) -> Element<'a> {
    if items.is_empty() {
        return content.into();
    }
    anchored::Anchored::new(content.into(), Some(items.into_iter().map(tree).collect())).into()
}

/// Like [`context`], for content drawn many times, such as a message: the
/// items are made only while the pointer is over it, and the content keeps its
/// state as they come and go.
pub fn context_when<'a>(
    content: impl Into<Element<'a>>,
    over: bool,
    items: impl FnOnce() -> Vec<Item>,
) -> Element<'a> {
    let items = over.then(|| items().into_iter().map(tree).collect());
    anchored::Anchored::new(content.into(), items).into()
}

/// A column of items for a popover, for menus opened by a button.
pub fn list(items: Vec<Item>) -> Element<'static> {
    let mut column = widget::column::with_capacity(items.len());
    for item in items {
        column = column.push(flat(item, 0));
    }
    widget::container(widget::scrollable(column))
        .padding(6)
        .max_width(300.0)
        .max_height(480.0)
        .class(theme::Container::Dropdown)
        .into()
}

fn flat(item: Item, depth: u16) -> Element<'static> {
    match item {
        Item::Divider => widget::divider::horizontal::light().into(),
        Item::Folder(label, items) => {
            let mut column = widget::column::with_capacity(items.len() + 1)
                .push(widget::container(crate::look::hint(label)).padding([6, 14]));
            for item in items {
                column = column.push(flat(item, depth + 1));
            }
            column.into()
        }
        Item::Do {
            label,
            icon: name,
            checked,
            press,
        } => {
            let mut children: Vec<Element<'static>> = Vec::new();
            if checked == Some(true) {
                children.push(crate::look::symbol("object-select-symbolic", 16));
            } else if checked.is_some() || depth > 0 {
                children.push(
                    widget::space::horizontal()
                        .width(Length::Fixed(16.0))
                        .into(),
                );
            }
            if let Some(name) = name {
                children.push(crate::look::symbol(name, 16));
            }
            children.push(widget::text::body(label.clone()).width(Length::Fill).into());
            row(children)
                .class(theme::Button::MenuItem)
                .name(label)
                .on_press_maybe(press)
                .into()
        }
    }
}

/// A button that opens a menu below itself. `name` identifies it.
pub fn button<'a>(
    model: &crate::model::Model,
    name: &str,
    trigger: impl Into<Element<'a>>,
    items: impl FnOnce() -> Vec<Item>,
) -> Element<'a> {
    let popover = widget::popover(trigger).position(widget::popover::Position::Bottom);
    if model.is_open(name) {
        popover
            .popup(list(items()))
            .on_close(crate::model::toggle(name))
            .into()
    } else {
        popover.into()
    }
}
