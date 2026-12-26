//! The message field and what goes with it: strips above it, suggestions
//! while typing, attachments, recording, and Send.

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::text_editor::{self, Binding, Content, Cursor, KeyPress, Position};
use cosmic::{Apply, theme, widget};

use super::{chats, viewer};
use crate::menu::{self, Item, item};
use crate::model::{Element, Message, Model, Task, edit, edit_task};
use crate::{list, look};
use cosmiczap_core::app::App;
use cosmiczap_core::app::LinkPreviewState;
use cosmiczap_core::audio::State;
use cosmiczap_core::model::{
    AccountId, Action, Chat, ChatId, ChatKind, ComposerFormat, Dialog, PickerTab,
};
use cosmiczap_core::ui::conversation as rules;
use cosmiczap_core::{markup, mentions, util};

const FIELD: &str = "composer";
const MENTIONS: &str = "mention-list";
const SUGGESTION_ROW: f32 = 40.0;
/// The field grows to this height, about six lines, and scrolls from there.
const TALLEST: f32 = 150.0;

fn field_id() -> widget::Id {
    widget::Id::new(FIELD)
}

// --- text and caret ------------------------------------------------------

/// Where character `at` of `text` is, as a line and a byte in it.
fn position(text: &str, at: usize) -> Position {
    let mut line = 0;
    let mut column = 0;
    for character in text.chars().take(at) {
        if character == '\n' {
            line += 1;
            column = 0;
        } else {
            column += character.len_utf8();
        }
    }
    Position { line, column }
}

/// The character of `text` at a line and a byte in it.
fn character(text: &str, position: Position) -> usize {
    let before: usize = text
        .split('\n')
        .take(position.line)
        .map(|line| line.chars().count() + 1)
        .sum();
    let line = text.split('\n').nth(position.line).unwrap_or_default();
    let within = line
        .char_indices()
        .take_while(|(byte, _)| *byte < position.column)
        .count();
    (before + within).min(text.chars().count())
}

fn caret(model: &Model) -> usize {
    character(&model.composer_text, model.composer.cursor().position)
}

/// The selected characters, if any are.
fn selected(model: &Model) -> Option<(usize, usize)> {
    let cursor = model.composer.cursor();
    let anchor = character(&model.composer_text, cursor.selection?);
    let caret = character(&model.composer_text, cursor.position);
    (anchor != caret).then(|| (anchor.min(caret), anchor.max(caret)))
}

/// Tells the core where the caret is, for what it inserts and formats.
fn report_caret(model: &Model) {
    let cursor = model.composer.cursor();
    let caret = character(&model.composer_text, cursor.position);
    let anchor = cursor
        .selection
        .map_or(caret, |anchor| character(&model.composer_text, anchor));
    App::set_composer_selection(&model.host, anchor, caret);
}

fn move_caret(content: &mut Content, text: &str, anchor: usize, caret: usize) {
    content.move_to(Cursor {
        position: position(text, caret),
        selection: (anchor != caret).then(|| position(text, anchor)),
    });
}

fn set_text(model: &mut Model, text: &str, anchor: usize, caret: usize) {
    model.composer = Content::with_text(text);
    move_caret(&mut model.composer, text, anchor, caret);
    text.clone_into(&mut model.composer_text);
}

// --- undo ----------------------------------------------------------------

type Owner = (AccountId, Option<ChatId>, Option<String>, u64);

/// Earlier and undone states of one draft. A chat, or a message being
/// edited, never undoes into another's text.
#[derive(Default)]
pub struct History {
    owner: Option<Owner>,
    past: Vec<(String, usize)>,
    undone: Vec<(String, usize)>,
    /// Typing one character after another is undone together.
    typing: bool,
}

impl History {
    const MOST: usize = 200;

    fn claim(&mut self, app: &App) -> bool {
        let owner = (
            app.account().id.clone(),
            app.open_chat.clone(),
            app.editing.clone(),
            app.composer_undo_epoch(),
        );
        if self.owner.as_ref() == Some(&owner) {
            return true;
        }
        *self = Self {
            owner: Some(owner),
            ..Self::default()
        };
        false
    }

    fn record(&mut self, text: &str, caret: usize, typing: bool) {
        if !(typing && self.typing) {
            if self.past.len() == Self::MOST {
                self.past.remove(0);
            }
            self.past.push((text.to_owned(), caret));
        }
        self.typing = typing;
        self.undone.clear();
    }

    /// The state before (or, for redo, after) the current one.
    fn step(&mut self, now: (String, usize), redo: bool) -> Option<(String, usize)> {
        let (from, to) = if redo {
            (&mut self.undone, &mut self.past)
        } else {
            (&mut self.past, &mut self.undone)
        };
        let state = from.pop()?;
        to.push(now);
        self.typing = false;
        Some(state)
    }
}

fn step_history(model: &mut Model, redo: bool) {
    let app = &model.app;
    model.history.claim(app);
    let now = (model.composer_text.clone(), caret(model));
    if let Some((text, caret)) = model.history.step(now, redo) {
        set_text(model, &text, caret, caret);
        model.app.composer = text;
        report_caret(model);
        close_suggestions(model);
        composing(model);
    }
}

// --- typing --------------------------------------------------------------

fn composing(model: &mut Model) {
    if let Some(chat) = model.app.open_chat.clone() {
        model.app.actions.push(Action::Composing {
            chat,
            composing: true,
        });
    }
}

fn close_suggestions(model: &mut Model) {
    model.app.emoji_start = None;
    model.app.mention_start = None;
}

pub fn act(model: &mut Model, action: text_editor::Action) -> Task {
    let typed = match &action {
        text_editor::Action::Edit(text_editor::Edit::Insert(character)) => Some(*character),
        _ => None,
    };
    let before = (model.composer_text.clone(), caret(model));
    model.list_focused = false;
    model.composer.perform(action);
    let text = model.composer.text();
    if text != model.composer_text {
        model.history.claim(&model.app);
        let typing = typed.is_some_and(|character| !character.is_whitespace());
        model.history.record(&before.0, before.1, typing);
        model.composer_text.clone_from(&text);
        model.app.composer = text;
        composing(model);
        suggest(model, typed);
    }
    let caret = caret(model);
    let app = &mut model.app;
    if rules::active_emoji(&app.composer, app.emoji_start, caret).is_none() {
        app.emoji_start = None;
    }
    if rules::active_mention(&app.composer, app.mention_start, caret).is_none() {
        app.mention_start = None;
    }
    report_caret(model);
    Task::none()
}

/// Opens the emoji or member suggestions after a `:` or `@` that stands
/// alone.
fn suggest(model: &mut Model, typed: Option<char>) {
    let caret = caret(model);
    let members = model
        .app
        .current_chat()
        .is_some_and(|chat| chat.is_group() && !chat.participants.is_empty());
    let app = &mut model.app;
    if typed == Some(':')
        && let Some(at) = rules::standalone_trigger(&app.composer, caret, ':')
    {
        app.picker = None;
        app.emoji_start = Some(at);
        app.emoji_selected = 0;
        app.mention_start = None;
    } else if typed == Some('@')
        && members
        && let Some(at) = rules::standalone_trigger(&app.composer, caret, '@')
    {
        app.emoji_start = None;
        app.mention_start = Some(at);
        app.mention_selected = 0;
    } else {
        app.emoji_selected = 0;
        app.mention_selected = 0;
    }
}

/// One row of the open suggestion list and what choosing it does.
struct Suggestion {
    mark: Mark,
    name: String,
    detail: String,
    pick: Action,
}

enum Mark {
    Emoji(&'static str),
    Person(String),
    Everyone,
}

fn suggestions(model: &Model) -> Vec<Suggestion> {
    let app = &model.app;
    let caret = caret(model);
    if let Some((end, query)) = rules::active_emoji(&app.composer, app.emoji_start, caret) {
        // One character after the colon is most often an emoticon, so it
        // suggests nothing and Enter sends it as typed.
        if query.chars().count() == 1 {
            return Vec::new();
        }
        let start = app.emoji_start.unwrap_or_default();
        return rules::emoji_candidates(app, query)
            .into_iter()
            .map(|found| Suggestion {
                mark: Mark::Emoji(found.emoji),
                name: found.shortcode,
                detail: found.name.to_owned(),
                pick: Action::InsertEmojiCompletion {
                    emoji: found.emoji.to_owned(),
                    start,
                    end,
                },
            })
            .collect();
    }
    let Some((end, query)) = rules::active_mention(&app.composer, app.mention_start, caret) else {
        return Vec::new();
    };
    let Some(chat) = app.current_chat() else {
        return Vec::new();
    };
    let start = app.mention_start.unwrap_or_default();
    app.mention_candidates(chat, query)
        .into_iter()
        .map(|(id, name)| {
            let everyone = id == mentions::ALL_ID;
            let detail = if everyone {
                mentions::everyone_alias(app.locale)
            } else {
                cosmiczap_core::model::phone_of(&id)
                    .map(util::phone)
                    .unwrap_or_default()
            };
            Suggestion {
                mark: if everyone {
                    Mark::Everyone
                } else {
                    Mark::Person(id.clone())
                },
                name: name.clone(),
                detail,
                pick: Action::InsertMention {
                    id,
                    name,
                    start,
                    end,
                },
            }
        })
        .collect()
}

fn suggestion_at(app: &App) -> usize {
    if app.emoji_start.is_some() {
        app.emoji_selected
    } else {
        app.mention_selected
    }
}

fn move_suggestion(model: &mut Model, down: bool) -> Task {
    let count = suggestions(model).len();
    if count == 0 {
        return Task::none();
    }
    let at = suggestion_at(&model.app).min(count - 1);
    let at = if down {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    };
    if model.app.emoji_start.is_some() {
        model.app.emoji_selected = at;
    } else {
        model.app.mention_selected = at;
    }
    list::reveal(model, MENTIONS, SUGGESTION_ROW, at)
}

fn pick_suggestion(model: &mut Model) {
    let at = suggestion_at(&model.app);
    let mut found = suggestions(model);
    if found.is_empty() {
        return;
    }
    let picked = found.swap_remove(at.min(found.len() - 1));
    model.app.actions.push(picked.pick);
}

fn suggestion_list(model: &Model) -> Option<Element<'_>> {
    let found = suggestions(model);
    if found.is_empty() {
        return None;
    }
    let total = found.len();
    let at = suggestion_at(&model.app).min(total - 1);
    let height = (total.min(6) as f32) * SUGGESTION_ROW;
    let rows = list::view(model, MENTIONS, SUGGESTION_ROW, total, |index| {
        let row = &found[index];
        let mark = match &row.mark {
            Mark::Emoji(emoji) => widget::text(*emoji).size(20).into(),
            Mark::Person(id) => {
                look::avatar(model.avatar(id), row.name.trim_start_matches('~'), 26.0)
            }
            Mark::Everyone => look::symbol("system-users-symbolic", 20),
        };
        widget::row::with_children(vec![
            widget::container(mark).center_x(Length::Fixed(30.0)).into(),
            chats::line(widget::text::body(row.name.clone())).into(),
            chats::line(look::hint(row.detail.clone()))
                .width(Length::Fill)
                .into(),
        ])
        .spacing(10)
        .align_y(Alignment::Center)
        .apply(widget::button::custom)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding([2, 10])
        .selected(index == at)
        .class(theme::Button::ListItem([8.0; 4]))
        .name(format!("{}, {}", row.name, row.detail))
        .on_press(Message::Do(row.pick.clone()))
        .into()
    });
    Some(
        widget::container(rows)
            .height(Length::Fixed(height + 8.0))
            .padding(4)
            .class(theme::Container::Dropdown)
            .into(),
    )
}

// --- pasting -------------------------------------------------------------

/// What the clipboard offers, richest first: files over a picture over text.
enum Pasted {
    Files(Vec<PathBuf>),
    Picture(Vec<u8>),
    Text(String),
}

const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/bmp"];

impl mime::AllowedMimeTypes for Pasted {
    fn allowed() -> Cow<'static, [String]> {
        std::iter::once("text/uri-list")
            .chain(PICTURES)
            .chain([
                "text/plain;charset=utf-8",
                "UTF8_STRING",
                "text/plain",
                "STRING",
            ])
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .into()
    }
}

impl TryFrom<(Vec<u8>, String)> for Pasted {
    type Error = &'static str;

    fn try_from((data, mime): (Vec<u8>, String)) -> Result<Self, Self::Error> {
        if PICTURES.contains(&mime.as_str()) {
            return Ok(Self::Picture(data));
        }
        let text = String::from_utf8(data).map_err(|_| "the clipboard's text is not UTF-8")?;
        if mime == "text/uri-list" {
            return Ok(Self::Files(super::files_of(&text)));
        }
        Ok(Self::Text(text))
    }
}

/// Pastes files, a picture or text. What the window system does not hand
/// over is asked of the core, which reads the clipboard its own way.
pub fn paste() -> Message {
    edit_task("paste", |_| {
        cosmic::iced::clipboard::read_data::<Pasted>().map(|pasted| {
            let pasted = std::sync::Arc::new(std::sync::Mutex::new(pasted));
            cosmic::Action::App(edit("pasted", move |model| {
                let pasted = pasted.lock().ok().and_then(|mut pasted| pasted.take());
                take_paste(model, pasted);
            }))
        })
    })
}

fn take_paste(model: &mut Model, pasted: Option<Pasted>) {
    match pasted {
        Some(Pasted::Files(paths)) => {
            model.app.host_stage_files(paths);
        }
        Some(Pasted::Picture(bytes)) => {
            model.app.host_stage_picture(&bytes);
        }
        Some(Pasted::Text(text)) => insert(model, &text),
        None => {
            if let Some(text) = model.app.host_paste() {
                insert(model, &text);
            }
        }
    }
}

fn insert(model: &mut Model, text: &str) {
    let text = text.replace("\r\n", "\n");
    let _ = act(
        model,
        text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(text))),
    );
}

// --- keys ----------------------------------------------------------------

/// What the field shows decides which keys it keeps.
#[derive(Clone, Copy)]
struct Keys {
    enter_sends: bool,
    suggesting: bool,
    /// Nothing typed and nothing under way: arrow up edits the last message.
    idle: bool,
}

fn binding(keys: Keys, press: KeyPress) -> Option<Binding<Message>> {
    let modifiers = press.modifiers;
    let plain = modifiers.is_empty();
    let command = modifiers.command();
    match press.key.as_ref() {
        // The window decides what Escape leaves.
        Key::Named(Named::Escape) => return None,
        Key::Named(Named::ArrowDown | Named::ArrowUp) if modifiers.alt() => return None,
        Key::Named(Named::ArrowDown) if plain && keys.suggesting => {
            return Some(Binding::Custom(edit_task("next suggestion", |model| {
                move_suggestion(model, true)
            })));
        }
        Key::Named(Named::ArrowUp) if plain && keys.suggesting => {
            return Some(Binding::Custom(edit_task("previous suggestion", |model| {
                move_suggestion(model, false)
            })));
        }
        Key::Named(Named::Enter | Named::Tab) if plain && keys.suggesting => {
            return Some(Binding::Custom(edit("pick suggestion", pick_suggestion)));
        }
        Key::Named(Named::ArrowUp) if plain && keys.idle => {
            return Some(Binding::Custom(edit("edit previous", |model| {
                if let Some(id) = model.app.previous_own_editable() {
                    model.app.actions.push(Action::Edit(id));
                }
            })));
        }
        Key::Named(Named::Home | Named::End) if keys.idle => return None,
        Key::Named(Named::PageUp | Named::PageDown | Named::Tab) => return None,
        Key::Named(Named::Enter) if !modifiers.shift() && !modifiers.alt() => {
            let sends = if keys.enter_sends { !command } else { command };
            return Some(if sends {
                Binding::Custom(edit("send", send))
            } else {
                Binding::Enter
            });
        }
        Key::Named(Named::Insert) if modifiers.shift() => return Some(Binding::Custom(paste())),
        _ => {}
    }
    if command && !modifiers.alt() {
        let format = |format| Some(Binding::Custom(format_selection(format)));
        match (press.key.to_latin(press.physical_key), modifiers.shift()) {
            (Some('v'), _) => return Some(Binding::Custom(paste())),
            (Some('z'), false) => {
                return Some(Binding::Custom(edit("undo", |model| {
                    step_history(model, false)
                })));
            }
            (Some('z'), true) | (Some('y'), false) => {
                return Some(Binding::Custom(edit("redo", |model| {
                    step_history(model, true)
                })));
            }
            (Some('x'), true) => return format(ComposerFormat::Strikethrough),
            (Some('m'), true) => return format(ComposerFormat::Monospace),
            (Some('i'), false) => return format(ComposerFormat::Italic),
            // Copy, cut and select all are the editor's; the rest of the
            // Ctrl keys are the window's shortcuts.
            (Some('a' | 'c' | 'x'), false) => {}
            _ if matches!(press.key, Key::Character(_)) => return None,
            _ => {}
        }
    }
    Binding::from_key_press(press)
}

fn format_selection(format: ComposerFormat) -> Message {
    edit("format", move |model| {
        if let Some((start, end)) = selected(model) {
            model
                .app
                .actions
                .push(Action::FormatComposer { format, start, end });
        }
    })
}

// --- sending -------------------------------------------------------------

/// Sends the draft, the attachments with it as their caption, or a voice
/// message that was refused before.
pub fn send(model: &mut Model) {
    let app = &mut model.app;
    let Some(chat) = app.open_chat.clone() else {
        return;
    };
    // An edit goes alone: files staged before it wait for the next message.
    let send_staged = !app.pending.is_empty() && app.editing.is_none();
    if !app.composer.trim().is_empty() || send_staged {
        let mentions = app.composer_mentions();
        let text = std::mem::take(&mut app.composer);
        app.actions.push(if send_staged {
            Action::SendPending {
                account: app.account().id.clone(),
                mentions,
                chat,
                caption: text,
            }
        } else {
            Action::SendText {
                chat,
                text,
                quoting: app.reply_to.clone(),
            }
        });
    } else if app.editing.is_none() && unsent_voice(app, &chat).is_some() {
        app.actions.push(Action::SendRecording);
    } else {
        return;
    }
    app.focus_composer = true;
    close_suggestions(model);
}

fn unsent_voice(app: &App, chat: &str) -> Option<usize> {
    app.unsent_voice
        .as_ref()
        .filter(|(unsent, _)| unsent == chat)
        .map(|(_, samples)| samples.len())
}

// --- views ---------------------------------------------------------------

pub fn view(model: &Model) -> Element<'_> {
    let app = &model.app;
    let Some(chat) = app.current_chat() else {
        return widget::space().into();
    };
    let mut column = widget::column::with_capacity(8).spacing(6);
    // An upload already under way stays cancellable while messages are
    // selected or if the chat turns read-only.
    if app.uploads.iter().any(|upload| upload.chat == chat.id) {
        column = column.push(strip(super::message::uploads(model, &chat.id)));
    }
    if app.selecting_in(&chat.id) {
        return column.push(selection_bar(model, chat)).into();
    }
    if let Some(refusal) = refusal(model, chat) {
        return column.push(refusal).into();
    }
    if app.recording.is_some() {
        return column
            .push_maybe(replying(model, chat))
            .push(recording(model))
            .into();
    }
    column = column.push_maybe(replying(model, chat));
    if app.pending.is_empty() {
        column = column.push_maybe(link_preview(model));
    }
    column = column
        .push_maybe(viewer::pending(model))
        .push_maybe(super::picker::view(model))
        .push_maybe(suggestion_list(model))
        .push(field_row(model, chat));
    column.into()
}

fn strip<'a>(content: impl Into<Element<'a>>) -> Element<'a> {
    widget::container(content)
        .padding([6, 12])
        .width(Length::Fill)
        .class(theme::Container::Card)
        .into()
}

/// Why nothing can be written here, where that is so.
fn refusal<'a>(model: &'a Model, chat: &'a Chat) -> Option<Element<'a>> {
    let app = &model.app;
    let said = |text: String| {
        widget::text::body(text)
            .apply(widget::container)
            .center_x(Length::Fill)
            .padding(12)
            .into()
    };
    if app.blocklist.contains(&chat.id) {
        let unblock = cosmiczap_core::ui::blocking::confirm(&chat.id, false, false);
        let enabled = app.is_connected() && app.blocklist.editable();
        let mut column = widget::column::with_capacity(3)
            .spacing(6)
            .align_x(Alignment::Center);
        if app.recording.is_some() {
            column = column.push(recording(model));
        }
        return Some(
            column
                .push(widget::text::body(model.tr("You blocked this contact")))
                .push(
                    widget::button::standard(cosmiczap_core::ui::blocking::label(app, &chat.id))
                        .on_press_maybe(enabled.then_some(Message::Do(unblock))),
                )
                .apply(widget::container)
                .center_x(Length::Fill)
                .padding(8)
                .into(),
        );
    }
    if chat.can_send() {
        return None;
    }
    if chat.kind == ChatKind::Broadcast {
        return Some(said(if chat.left {
            model.tr("You left this channel")
        } else {
            model.tr("Channels are read-only in CosmicZap")
        }));
    }
    // Either we left the group here, or the phone says we are no longer in it.
    let ours = app.our_ids();
    let left =
        chat.left || (!ours.is_empty() && !chat.participants.is_empty() && !chat.lists_any(&ours));
    Some(said(if left {
        model.tr("You left this group")
    } else {
        model
            .tr("Only {admins} can send messages")
            .replace("{admins}", &model.tr("admins"))
    }))
}

/// The strip saying what the draft answers, edits, or could not send.
fn replying<'a>(model: &'a Model, chat: &'a Chat) -> Option<Element<'a>> {
    let app = &model.app;
    let mut column = widget::column::with_capacity(2).spacing(6);
    let mut any = false;
    if app.editing.is_some() {
        return Some(strip_with(
            "edit-symbolic",
            model.tr("Editing message"),
            None,
            model.tr("Stop editing (Esc)"),
            Action::CancelEdit,
        ));
    }
    if let Some(samples) = unsent_voice(app, &chat.id) {
        let seconds = (samples as f64 / f64::from(cosmiczap_core::voice::RATE))
            .round()
            .max(1.0) as u32;
        column = column.push(strip_with(
            "audio-input-microphone-symbolic",
            model
                .tr("Voice message ({duration}) not sent")
                .replace("{duration}", &util::duration(seconds)),
            None,
            model.tr("Discard voice message"),
            Action::DiscardUnsentVoice,
        ));
        any = true;
    }
    if let Some(target) = &app.reply_to {
        let cancel = model.tr("Cancel reply (Esc)");
        let shown = match app.reply_preview(target, &chat.id) {
            Some(quoted) => {
                let who = if quoted.from_me {
                    model.tr("You")
                } else {
                    app.display_name_or(&quoted.sender, quoted.sender_name.as_deref())
                };
                Some((
                    model.tr("Replying to {who}").replace("{who}", &who),
                    markup::plain(&quoted.summary_in(app.locale), &app.mention_list(quoted)),
                ))
            }
            // Losing the source page must never silently turn a private
            // reply into an unquoted send.
            None if target.chat.is_some() => Some((
                model.tr("Original group message unavailable"),
                String::new(),
            )),
            None => None,
        };
        if let Some((title, line)) = shown {
            column = column.push(strip_with(
                "mail-reply-sender-symbolic",
                title,
                Some(line),
                cancel,
                Action::CancelReply,
            ));
            any = true;
        }
    }
    any.then(|| column.into())
}

fn strip_with<'a>(
    icon: &'static str,
    title: String,
    line: Option<String>,
    close: String,
    action: Action,
) -> Element<'a> {
    let mut text = widget::column::with_capacity(2)
        .push(look::accent_text(title))
        .width(Length::Fill);
    if let Some(line) = line.filter(|line| !line.is_empty()) {
        text = text.push(chats::line(look::hint(line)));
    }
    strip(
        widget::row::with_children(vec![
            look::symbol(icon, 16),
            text.into(),
            look::icon_button("window-close-symbolic", close, Some(Message::Do(action))),
        ])
        .spacing(10)
        .align_y(Alignment::Center),
    )
}

fn link_preview(model: &Model) -> Option<Element<'_>> {
    let shown = model.app.shown_preview()?;
    let composed = match &shown.state {
        LinkPreviewState::Dismissed => return None,
        LinkPreviewState::Loading => {
            return Some(strip(look::hint(model.tr("Loading preview…"))));
        }
        LinkPreviewState::Ready(composed) => composed,
    };
    let preview = &composed.preview;
    let mut text = widget::column::with_capacity(3)
        .push(look::hint(
            cosmiczap_core::ui::info::domain(&preview.url).to_owned(),
        ))
        .width(Length::Fill);
    if let Some(title) = &preview.title {
        text = text.push(chats::line(widget::text::heading(title.as_str())));
    }
    if let Some(description) = &preview.description {
        text = text.push(chats::line(look::hint(description.as_str())));
    }
    let picture = composed.thumbnail.as_ref().map(|bytes| {
        widget::image(look::picture(bytes))
            .width(56.0)
            .height(56.0)
            .content_fit(cosmic::iced::ContentFit::Cover)
            .border_radius([8.0; 4])
    });
    Some(strip(
        widget::row::with_capacity(3)
            .push_maybe(picture)
            .push(text)
            .push(look::icon_button(
                "window-close-symbolic",
                model.tr("Remove link preview"),
                Some(Message::Do(Action::DismissLinkPreview)),
            ))
            .spacing(10)
            .align_y(Alignment::Center),
    ))
}

fn attach_menu(model: &Model, chat: &Chat) -> Vec<Item> {
    let id = &chat.id;
    vec![
        item(
            model.tr("Send files"),
            "mail-attachment-symbolic",
            Action::Attach { documents: false },
        ),
        item(
            model.tr("Take photo"),
            "camera-photo-symbolic",
            Action::OpenCamera,
        ),
        item(
            model.tr("Send as document"),
            "text-x-generic-symbolic",
            Action::Attach { documents: true },
        ),
        item(
            model.tr("Send location"),
            "mark-location-symbolic",
            Action::ShowDialog(Dialog::SendLocation(id.clone())),
        ),
        item(
            model.tr("Send contact"),
            "avatar-default-symbolic",
            Action::ShowDialog(Dialog::SendContact(id.clone())),
        ),
        item(
            model.tr("Create poll"),
            "view-list-symbolic",
            Action::ShowDialog(Dialog::CreatePoll(id.clone())),
        ),
    ]
}

fn field_menu(model: &Model) -> Vec<Item> {
    let entry = |label: String, icon, press: Option<Message>| match press {
        Some(press) => item(label, icon, press),
        None => menu::disabled(label, icon),
    };
    let range = selected(model);
    let with =
        |make: fn(usize, usize) -> Action| range.map(|(start, end)| Message::Do(make(start, end)));
    let format = |kind| range.map(|_| format_selection(kind));
    vec![
        entry(
            model.tr("Cut"),
            "edit-cut-symbolic",
            with(|start, end| Action::CutComposer { start, end }),
        ),
        entry(
            model.tr("Copy"),
            "edit-copy-symbolic",
            with(|start, end| Action::CopyComposer { start, end }),
        ),
        entry(model.tr("Paste"), "edit-paste-symbolic", Some(paste())),
        entry(
            model.tr("Select all"),
            "edit-select-all-symbolic",
            Some(Message::Composer(text_editor::Action::SelectAll)),
        ),
        Item::Divider,
        entry(
            model.tr("Bold"),
            "format-text-bold-symbolic",
            format(ComposerFormat::Bold),
        ),
        entry(
            model.tr("Italic"),
            "format-text-italic-symbolic",
            format(ComposerFormat::Italic),
        ),
        entry(
            model.tr("Strikethrough"),
            "format-text-strikethrough-symbolic",
            format(ComposerFormat::Strikethrough),
        ),
        entry(
            model.tr("Monospace"),
            "font-x-generic-symbolic",
            format(ComposerFormat::Monospace),
        ),
    ]
}

fn field_row<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let editing = app.editing.is_some();
    let mut row = widget::row::with_capacity(6)
        .spacing(4)
        .align_y(Alignment::End);
    if !editing {
        let plus = look::icon_button(
            "list-add-symbolic",
            model.tr("Attach"),
            Some(Message::Do(Action::SetComposerTools(
                !app.composer_tools_open,
            ))),
        );
        let popover = widget::popover(plus).position(widget::popover::Position::Bottom);
        row = row.push(if app.composer_tools_open {
            popover
                .popup(menu::list(attach_menu(model, chat)))
                .on_close(Message::Do(Action::SetComposerTools(false)))
        } else {
            popover
        });
        row = row.push(look::icon_button(
            "face-smile-symbolic",
            model.tr("Emoji, GIFs, and stickers"),
            Some(Message::Do(Action::TogglePicker(rules::emoji_button_tab(
                app.picker,
                app.settings.picker_tab,
            )))),
        ));
    }
    row = row.push(menu::context(field(model), field_menu(model)));
    if !editing && (app.pending_supports_view_once() || app.pending_view_once) {
        let on = app.pending_view_once;
        row = row.push(widget::tooltip(
            widget::button::icon(look::named("view-reveal-symbolic"))
                .selected(on)
                .name(model.tr("View once"))
                .on_press(Message::Do(Action::SetPendingViewOnce(!on))),
            widget::text::caption(
                model.tr("The recipient can open this photo only once, on their phone."),
            ),
            widget::tooltip::Position::Top,
        ));
    }
    let ready = !app.composer.trim().is_empty()
        || (!editing && !app.pending.is_empty())
        || (!editing && unsent_voice(app, &chat.id).is_some());
    row = row.push(if !ready && !editing {
        look::icon_button(
            "audio-input-microphone-symbolic",
            model.tr("Record a voice message"),
            Some(Message::Do(Action::StartRecording)),
        )
    } else {
        send_button(
            model,
            if editing {
                "object-select-symbolic"
            } else {
                "mail-send-symbolic"
            },
            ready.then(|| edit("send", send)),
        )
    });
    row.into()
}

fn send_button<'a>(model: &Model, icon: &'static str, press: Option<Message>) -> Element<'a> {
    let label = model.tr("Send");
    widget::tooltip(
        widget::button::icon(look::named(icon))
            .class(theme::Button::Suggested)
            .name(label.clone())
            .on_press_maybe(press),
        widget::text::caption(label),
        widget::tooltip::Position::Top,
    )
    .into()
}

fn field(model: &Model) -> Element<'_> {
    let app = &model.app;
    let hint = if app.pending.is_empty() {
        model.tr("Type a message")
    } else {
        model.tr("Add a caption")
    };
    let keys = Keys {
        enter_sends: app.settings.enter_sends,
        suggesting: !suggestions(model).is_empty(),
        idle: app.composer.is_empty() && app.pending.is_empty() && app.editing.is_none(),
    };
    widget::text_editor::text_editor(&model.composer)
        .context_menu(false)
        .id(field_id())
        .placeholder(hint)
        .on_action(Message::Composer)
        .key_binding(move |press| binding(keys, press))
        .padding([8, 12])
        .max_height(TALLEST)
        .apply(widget::container)
        .width(Length::Fill)
        .into()
}

fn selection_bar<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let selected = app
        .selection
        .as_ref()
        .map_or(&[][..], |(_, selected)| selected.as_slice());
    let messages = app
        .conversations
        .get(&chat.id)
        .map_or(&[][..], |conversation| conversation.messages.as_slice());
    let forwardable = !selected.is_empty()
        && messages
            .iter()
            .filter(|message| selected.contains(&message.id))
            .all(cosmiczap_core::app::can_forward);
    let revocable =
        rules::selection_can_revoke(messages, selected, util::now(), app.moderates(&chat.id));
    let delete = |for_everyone| {
        Message::Do(Action::ShowDialog(Dialog::ConfirmDeleteSelection {
            chat: chat.id.clone(),
            messages: selected.to_vec(),
            for_everyone,
        }))
    };
    let count = cosmiczap_core::i18n::ngettext(
        app.locale,
        "{count} selected",
        "{count} selected",
        selected.len() as u32,
    )
    .replace("{count}", &selected.len().to_string());
    let choices = move || {
        let icon = "user-trash-symbolic";
        vec![
            if revocable {
                item(model.tr("Delete for everyone"), icon, delete(true))
            } else {
                menu::disabled(model.tr("Delete for everyone"), icon)
            },
            item(model.tr("Delete for me"), icon, delete(false)),
        ]
    };
    let trigger = widget::button::destructive(model.tr("Delete…"))
        .on_press_maybe((!selected.is_empty()).then(|| crate::model::toggle("delete-selection")));
    strip(
        widget::row::with_capacity(4)
            .push(look::icon_button(
                "window-close-symbolic",
                model.tr("Cancel selection"),
                Some(Message::Do(Action::CancelSelection)),
            ))
            .push(widget::text::heading(count).width(Length::Fill))
            .push(menu::button(model, "delete-selection", trigger, choices))
            .push(
                widget::button::suggested(model.tr("Forward…")).on_press_maybe(forwardable.then(
                    || {
                        Message::Do(Action::ShowDialog(Dialog::Forward {
                            chat: chat.id.clone(),
                            messages: selected.to_vec(),
                        }))
                    },
                )),
            )
            .spacing(8)
            .align_y(Alignment::Center),
    )
}

/// Bars of a recording, as many as fit a strip.
const BARS: usize = 60;

fn levels<'a>(levels: &[f32], whole: bool) -> Element<'a> {
    let shown: Vec<f32> = if whole && !levels.is_empty() {
        (0..BARS)
            .map(|bar| {
                let from = bar * levels.len() / BARS;
                let to = ((bar + 1) * levels.len() / BARS).clamp(from + 1, levels.len().max(1));
                levels[from.min(levels.len() - 1)..to]
                    .iter()
                    .fold(0.0_f32, |peak, level| peak.max(*level))
            })
            .collect()
    } else {
        levels[levels.len().saturating_sub(BARS)..].to_vec()
    };
    widget::row::with_children(
        shown
            .into_iter()
            .map(|level| {
                widget::space()
                    .apply(widget::container)
                    .width(2.0)
                    .height(2.0 + (level * 4.0).min(1.0) * 22.0)
                    .class(theme::Container::custom(|theme| {
                        cosmic::iced::widget::container::Style {
                            background: Some(cosmic::iced::Background::Color(
                                theme.cosmic().accent_color().into(),
                            )),
                            ..Default::default()
                        }
                    }))
                    .into()
            })
            .collect::<Vec<_>>(),
    )
    .spacing(1)
    .align_y(Alignment::Center)
    .height(Length::Fixed(28.0))
    .into()
}

fn recording(model: &Model) -> Element<'_> {
    let Some(recorder) = &model.app.recording else {
        return widget::space().into();
    };
    let act = |icon, label: String, action: Option<Action>| {
        look::icon_button(icon, label, action.map(Message::Do))
    };
    let elapsed = recorder.elapsed();
    let playback = recorder.playback();
    let active = matches!(playback.state, State::Playing | State::Paused);
    let time = if active { playback.position } else { elapsed };
    let mut row = widget::row::with_capacity(6)
        .push(act(
            "user-trash-symbolic",
            model.tr("Discard"),
            Some(Action::CancelRecording),
        ))
        .spacing(10)
        .align_y(Alignment::Center);
    if recorder.is_paused() {
        row = row.push(if playback.state == State::Playing {
            act(
                "media-playback-pause-symbolic",
                model.tr("Pause playback"),
                Some(Action::PlayRecording),
            )
        } else {
            act(
                "media-playback-start-symbolic",
                model.tr("Play recording"),
                Some(Action::PlayRecording),
            )
        });
        let fraction = if active && playback.total > Duration::ZERO {
            playback.position.as_secs_f32() / playback.total.as_secs_f32()
        } else {
            0.0
        };
        row = row.push(
            widget::column::with_children(vec![
                levels(&recorder.levels(), true),
                widget::slider(0.0..=1.0, fraction, |at| {
                    Message::Do(Action::SeekRecording(at))
                })
                .step(0.01_f32)
                .into(),
            ])
            .width(Length::Fill),
        );
    } else {
        row = row.push(look::dot(!recorder.listening()));
        row = row.push(
            widget::container(levels(&recorder.levels(), false))
                .width(Length::Fill)
                .align_x(Alignment::End)
                .clip(true),
        );
    }
    row = row.push(widget::text::body(util::duration(time.as_secs() as u32)));
    row = row.push(if recorder.is_paused() {
        act(
            "audio-input-microphone-symbolic",
            model.tr("Resume recording"),
            Some(Action::ResumeRecording),
        )
    } else {
        act(
            "media-playback-pause-symbolic",
            model.tr("Pause recording"),
            recorder.listening().then_some(Action::PauseRecording),
        )
    });
    row = row.push(send_button(
        model,
        "mail-send-symbolic",
        Some(Message::Do(Action::SendRecording)),
    ));
    strip(row)
}

// --- after a frame -------------------------------------------------------

pub fn settle(model: &mut Model) -> Task {
    let selection_change = App::take_composer_selection_change(&model.host);
    let same_draft = model.history.claim(&model.app);
    if model.app.composer != model.composer_text {
        // The core changed the draft: another chat, a send, an emoji.
        if same_draft {
            let before = caret(model);
            model.history.record(&model.composer_text, before, false);
        }
        let text = model.app.composer.clone();
        let end = text.chars().count();
        let (anchor, caret) = App::composer_selection(&model.host).unwrap_or((end, end));
        set_text(model, &text, anchor.min(end), caret.min(end));
        report_caret(model);
    } else if let Some((anchor, caret)) = selection_change {
        let end = model.composer_text.chars().count();
        move_caret(
            &mut model.composer,
            &model.composer_text,
            anchor.min(end),
            caret.min(end),
        );
        report_caret(model);
    }
    let app = &mut model.app;
    app.emoji_list_shown = app.emoji_start.is_some();
    if app.recording.is_some() {
        // The clock and the levels move without anyone touching the window.
        let _ = model.wake.send(Duration::from_millis(80));
    }
    let app = &mut model.app;
    let writable = app.current_chat().is_some_and(Chat::can_send) && app.chat_view();
    if app.focus_composer
        && writable
        && app.image_preview.is_none()
        && app.sticker_view.is_none()
        && app.dialog.is_none()
    {
        app.focus_composer = false;
        model.list_focused = false;
        return cosmic::iced::runtime::widget::operation::focus(field_id());
    }
    Task::none()
}

/// Whether Ctrl+. may open the picker: only beside a field to put it in.
pub fn takes_emoji(app: &App) -> bool {
    app.chat_view()
        && app.current_chat().is_some_and(|chat| {
            chat.can_send() && !app.blocklist.contains(&chat.id) && !app.selecting_in(&chat.id)
        })
        && app.editing.is_none()
        && app.dialog.is_none()
        && !app.show_update
        && app.picker != Some(PickerTab::Emoji)
        && app.reaction_target.is_none()
        && app.recording.is_none()
        && (app.call.is_none() || app.call_surface_hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_positions_survive_lines_and_wide_characters() {
        let text = "olá 👋\nção";
        for at in 0..=text.chars().count() {
            assert_eq!(character(text, position(text, at)), at, "at {at}");
        }
        assert_eq!(position(text, 5), Position { line: 0, column: 9 });
        assert_eq!(position(text, 6), Position { line: 1, column: 0 });
    }

    #[test]
    fn typed_characters_are_undone_together() {
        let mut history = History::default();
        history.record("", 0, true);
        history.record("a", 1, true);
        history.record("ab", 2, false);
        let undone = history.step(("ab ".into(), 3), false);
        assert_eq!(undone, Some(("ab".into(), 2)));
        let undone = history.step(("ab".into(), 2), false);
        assert_eq!(undone, Some((String::new(), 0)));
        let redone = history.step((String::new(), 0), true);
        assert_eq!(redone, Some(("ab".into(), 2)));
    }

    #[test]
    fn changing_the_chat_clears_the_previous_drafts_undo_history() {
        use cosmiczap_core::{app::host::Host, backend::Waker, paths::AppDirs, settings::Settings};

        let dirs = AppDirs::under(
            &std::env::temp_dir().join(format!("cosmiczap-composer-test-{}", std::process::id())),
        );
        let (app, _) = App::headless(dirs, Settings::default());
        let host = Host::new(&Waker::default(), |_| {});
        let (wake, _) = tokio::sync::mpsc::unbounded_channel();
        let mut model = Model::new(app, host, wake);
        model.app.open_chat = Some("first".into());
        model.app.composer = "first draft".into();
        let _ = settle(&mut model);
        model.history.record("earlier edit", 0, false);

        model.app.open_chat = Some("second".into());
        model.app.composer = "second draft".into();
        let _ = settle(&mut model);
        step_history(&mut model, false);

        assert_eq!(model.app.composer, "second draft");
    }

    /// Send saves an edit; files staged before it wait for the next message.
    #[test]
    fn an_edit_with_staged_files_is_sent_without_them() {
        use cosmiczap_core::{app::host::Host, backend::Waker, paths::AppDirs, settings::Settings};

        let root = std::env::temp_dir().join(format!("cosmiczap-edit-test-{}", std::process::id()));
        let (app, _) = App::headless(AppDirs::under(&root), Settings::default());
        let host = Host::new(&Waker::default(), |_| {});
        let (wake, _) = tokio::sync::mpsc::unbounded_channel();
        let mut model = Model::new(app, host, wake);
        model.app.open_chat = Some("chat".into());
        model
            .app
            .stage(cosmiczap_core::app::Pending::File("Report.pdf".into()));
        assert_eq!(model.app.pending.len(), 1);
        model.app.editing = Some("own".into());
        model.app.actions.clear();

        send(&mut model);
        assert!(model.app.actions.is_empty(), "an empty edit sends nothing");

        model.app.composer = "Updated text".into();
        send(&mut model);
        assert!(matches!(
            model.app.actions.as_slice(),
            [Action::SendText { text, .. }] if text == "Updated text"
        ));
        assert_eq!(model.app.pending.len(), 1, "the file stays staged");

        model.app.actions.clear();
        model.app.editing = None;
        send(&mut model);
        assert!(matches!(
            model.app.actions.as_slice(),
            [Action::SendPending { .. }]
        ));
    }

    #[test]
    fn a_pasted_picture_wins_over_its_address() {
        let allowed = <Pasted as mime::AllowedMimeTypes>::allowed();
        let at = |wanted: &str| allowed.iter().position(|mime| mime == wanted);
        assert!(at("text/uri-list") < at("image/png"));
        assert!(at("image/png") < at("text/plain"));
        assert!(matches!(
            Pasted::try_from((vec![1], "image/png".to_owned())),
            Ok(Pasted::Picture(_))
        ));
    }
}
