//! Search the open conversation by text, day, or both.

use crate::look::Clears as _;
use cosmic::iced::{
    Length,
    keyboard::{Event as KeyEvent, Key, key::Named},
};
use cosmic::widget as w;
use cosmiczap_core::{
    model::{Action, ChatKind},
    util,
};

use crate::{
    look,
    model::{Element, Message, Model, Task, edit},
};

const CALENDAR: &str = "chat-search.calendar";

fn field() -> w::Id {
    w::Id::new("chat-search")
}

fn pick(model: &Model, index: usize) -> Option<Message> {
    let hit = model.app.chat_search_hits.get(index)?;
    let action = Action::OpenMessage {
        chat: hit.chat.clone(),
        message: hit.id.clone(),
    };
    Some(Message::Batch(vec![
        edit("select search result", move |model| {
            model.app.chat_search_selected = Some(index);
            if model.size.width < 1020.0 {
                model.app.chat_search_open = false;
                model.app.chat_search_calendar = false;
                model.open.remove(CALENDAR);
            }
        }),
        action.into(),
    ]))
}

pub fn view(model: &Model) -> Element<'_> {
    let app = &model.app;
    let toggle = edit("search calendar", |model| {
        let app = &mut model.app;
        app.chat_search_calendar = !app.chat_search_calendar;
        if app.chat_search_calendar {
            app.chat_search_month = app.chat_search_day.unwrap_or_else(util::today);
            model.open.insert(CALENDAR.to_owned());
        } else {
            model.open.remove(CALENDAR);
        }
    });
    let mut input = w::search_input(model.tr("Search"), &app.chat_search)
        .id(field())
        .on_input(|value| Action::ChatSearch(value).into())
        .clears(&app.chat_search, Action::ChatSearch(String::new()).into());
    if !app.chat_search_calendar
        && let Some(message) = pick(model, app.chat_search_selected.unwrap_or(0))
    {
        input = input.on_submit(move |_| message.clone());
    }
    let mut pane = w::column::with_capacity(6)
        .spacing(cosmic::theme::spacing().space_xs)
        .push(
            w::row::with_capacity(2)
                .align_y(cosmic::iced::Alignment::Center)
                .push(look::icon_button(
                    "window-close-symbolic",
                    model.tr("Close search"),
                    Message::Do(Action::CloseChatSearch),
                ))
                .push(w::text::heading(model.tr("Search messages"))),
        )
        .push(
            w::row::with_capacity(2)
                .push(look::icon_button(
                    "x-office-calendar-symbolic",
                    model.tr("Filter by date"),
                    toggle,
                ))
                .push(Element::new(SearchInput {
                    inner: input,
                    arrows: !app.chat_search_calendar,
                })),
        );
    if let Some(day) = app.chat_search_day {
        pane = pane.push(
            w::row::with_capacity(2)
                .push(
                    w::button::suggested(util::short_date(app.locale, day)).on_press(edit(
                        "open selected day",
                        move |model| {
                            model.app.chat_search_month = day;
                            model.app.chat_search_calendar = true;
                            model.open.insert(CALENDAR.to_owned());
                        },
                    )),
                )
                .push(look::icon_button(
                    "edit-clear-symbolic",
                    model.tr("Clear the day filter"),
                    Message::Batch(vec![
                        edit("fold search calendar", |model| {
                            model.open.remove(CALENDAR);
                        }),
                        Action::SetChatSearchDay(None).into(),
                    ]),
                )),
        );
    }
    if app.chat_search_calendar {
        pane = pane.push(calendar(model));
    }
    pane = pane
        .push(w::divider::horizontal::light())
        .push(results(model));
    w::container(pane)
        .padding(cosmic::theme::spacing().space_s)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn calendar(model: &Model) -> Element<'_> {
    let app = &model.app;
    let month = app.chat_search_month.first_of_month();
    let today = util::today();
    let step = |next: bool| {
        edit("change search month", move |model| {
            let month = model.app.chat_search_month.first_of_month();
            let adjacent = if next {
                month.last_of_month().tomorrow()
            } else {
                month.yesterday()
            };
            if let Ok(day) = adjacent {
                model.app.chat_search_month = day.first_of_month();
            }
        })
    };
    let mut header = w::row::with_capacity(3)
        .push(look::icon_button(
            "go-previous-symbolic",
            model.tr("Previous month"),
            step(false),
        ))
        .push(w::text::heading(util::month_heading(app.locale, month)).width(Length::Fill));
    if month < today.first_of_month() {
        header = header.push(look::icon_button(
            "go-next-symbolic",
            model.tr("Next month"),
            step(true),
        ));
    }
    let headings = w::row::with_children(
        util::weekday_headings(app.locale)
            .into_iter()
            .map(|name| {
                w::text::caption(name.to_string())
                    .width(Length::Fill)
                    .align_x(cosmic::iced::Alignment::Center)
                    .into()
            })
            .collect::<Vec<_>>(),
    );
    let mut grid = w::column::with_capacity(8).push(header).push(headings);
    let lead = i16::from(month.weekday().to_monday_zero_offset());
    for week in 0..6 {
        let mut row = w::row::with_capacity(7);
        for col in 0..7 {
            let day = week * 7 + col - lead + 1;
            let date = i8::try_from(day)
                .ok()
                .and_then(|day| jiff::civil::Date::new(month.year(), month.month(), day).ok());
            if let Some(date) = date {
                let selected = app.chat_search_day == Some(date);
                row = row.push(
                    w::button::custom(w::text(day.to_string()))
                        .class(if selected {
                            cosmic::theme::Button::Suggested
                        } else {
                            cosmic::theme::Button::Text
                        })
                        .name(util::long_date(app.locale, date))
                        .padding(4)
                        .width(Length::Fill)
                        .on_press_maybe((date <= today).then(|| {
                            Message::Batch(vec![
                                edit("fold search calendar", |model| {
                                    model.open.remove(CALENDAR);
                                }),
                                Action::SetChatSearchDay((!selected).then_some(date)).into(),
                            ])
                        })),
                );
            } else {
                row = row.push(w::space::horizontal().width(Length::Fill));
            }
        }
        grid = grid.push(row);
    }
    grid.into()
}

fn results(model: &Model) -> Element<'_> {
    let app = &model.app;
    let query = app.chat_search.trim();
    if query.is_empty() && app.chat_search_day.is_none() {
        let title = app
            .current_chat()
            .map(|chat| app.chat_title(chat))
            .unwrap_or_default();
        return look::hint(model.tr("Search messages with {}").replace("{}", &title)).into();
    }
    if app.chat_search_hits.is_empty() {
        return if app.chat_search_pending {
            w::indeterminate_circular().into()
        } else {
            look::empty(
                "system-search-symbolic",
                model.tr("No messages found"),
                model.tr("Try another word or pick a different day."),
            )
        };
    }
    let mut results = w::column::with_capacity(app.chat_search_hits.len() + 1);
    for (index, hit) in app.chat_search_hits.iter().enumerate() {
        let line = hit
            .text_matching(query)
            .unwrap_or_else(|| hit.summary_in(app.locale));
        let line = app.preview_line(&line, hit);
        let stamp = util::chat_stamp(app.locale, hit.timestamp);
        let mut row = w::column::with_capacity(3).push(look::hint(stamp));
        if !hit.from_me && ChatKind::from_id(&hit.chat) == ChatKind::Group {
            let sender = app.display_name_or(&hit.sender, hit.sender_name.as_deref());
            row = row.push(w::text::caption_heading(
                sender
                    .split_whitespace()
                    .next()
                    .unwrap_or(&sender)
                    .to_owned(),
            ));
        }
        results = results.push(
            w::button::custom(row.push(w::text::body(
                cosmiczap_core::ui::pane::snippet(&line, query).0,
            )))
            .width(Length::Fill)
            .selected(app.chat_search_selected == Some(index))
            .class(look::row_class())
            .on_press_maybe(pick(model, index)),
        );
    }
    if app.chat_search_truncated {
        results = results.push(look::hint(
            model
                .tr("Only the newest {} matches are listed. Narrow the search or pick a day.")
                .replace("{}", &app.chat_search_hits.len().to_string()),
        ));
    }
    w::scrollable(results)
        .id(w::Id::new("chat-search.results"))
        .height(Length::Fill)
        .into()
}

pub fn settle(model: &mut Model) -> Task {
    if !model.app.chat_search_visible() {
        model.open.remove(CALENDAR);
    }
    if !model.is_open(CALENDAR) {
        model.app.chat_search_calendar = false;
    }
    if model.app.chat_search_visible() && std::mem::take(&mut model.app.focus_chat_search) {
        return w::text_input::focus(field());
    }
    Task::none()
}

use cosmic::{
    Renderer, Theme,
    iced::core::{
        Clipboard, Event, Rectangle, Shell, Size, Widget,
        layout::{self, Layout},
        mouse, renderer,
        widget::{Operation, Tree, tree},
    },
};

/// Lets the focused text field keep its normal editing and focus behavior,
/// while plain Up and Down belong to the result list.
struct SearchInput<'a> {
    inner: w::TextInput<'a, Message>,
    arrows: bool,
}

impl Widget<Message, Theme, Renderer> for SearchInput<'_> {
    fn size(&self) -> Size<Length> {
        Widget::size(&self.inner)
    }
    fn tag(&self) -> tree::Tag {
        Widget::tag(&self.inner)
    }
    fn state(&self) -> tree::State {
        Widget::state(&self.inner)
    }
    fn children(&self) -> Vec<Tree> {
        Widget::children(&self.inner)
    }
    fn diff(&mut self, tree: &mut Tree) {
        Widget::diff(&mut self.inner, tree);
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        Widget::layout(&mut self.inner, tree, renderer, limits)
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
        Widget::draw(
            &self.inner,
            tree,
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
        Widget::operate(&mut self.inner, tree, layout, renderer, operation);
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        Widget::mouse_interaction(&self.inner, tree, layout, cursor, viewport, renderer)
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
        if self.arrows
            && tree
                .state
                .downcast_ref::<w::text_input::State>()
                .is_focused()
            && let Event::Keyboard(KeyEvent::KeyPressed {
                key: Key::Named(named),
                modifiers,
                ..
            }) = event
            && modifiers.is_empty()
            && matches!(named, Named::ArrowUp | Named::ArrowDown)
        {
            let down = *named == Named::ArrowDown;
            shell.publish(crate::model::edit_task(
                "move search selection",
                move |model| {
                    let count = model.app.chat_search_hits.len();
                    if count == 0 {
                        return Task::none();
                    }
                    let selected = model.app.chat_search_selected;
                    let next = if down {
                        Some(selected.map_or(0, |index| (index + 1).min(count - 1)))
                    } else {
                        selected.map(|index| index.saturating_sub(1))
                    };
                    model.app.chat_search_selected = next;
                    next.map_or_else(Task::none, |index| {
                        cosmic::iced::widget::operation::snap_to(
                            w::Id::new("chat-search.results"),
                            cosmic::iced::widget::scrollable::RelativeOffset {
                                x: None,
                                y: Some(index as f32 / count.saturating_sub(1).max(1) as f32),
                            },
                        )
                    })
                },
            ));
            shell.capture_event();
            return;
        }
        Widget::update(
            &mut self.inner,
            tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }
}
