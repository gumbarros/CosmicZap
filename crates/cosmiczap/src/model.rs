//! The frontend's state and its one message type.
//!
//! Everything about accounts, chats and messages lives in the core's
//! [`App`]. A view reads it through [`Model`] and answers with a [`Message`]:
//! an application [`Action`], or an [`Edit`] of a field a widget is bound to.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cosmic::iced::{Size, keyboard, window};
use cosmic::widget::{self, text_editor};
use cosmiczap_core::app::App;
use cosmiczap_core::app::host::Host;
use cosmiczap_core::model::Action;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

pub type Element<'a> = cosmic::Element<'a, Message>;
pub type Task = cosmic::app::Task<Message>;

#[derive(Clone, Debug)]
pub enum Message {
    /// Queues an application action.
    Do(Action),
    /// Changes frontend state or a field a widget is bound to.
    Edit(Edit),
    /// Several messages from one gesture, in order.
    Batch(Vec<Message>),
    /// The pointer's main button went up, wherever it was.
    PointerUp,
    /// The pointer came into the window, or left it.
    PointerInside(bool),
    Composer(text_editor::Action),
    /// The core asked for a frame.
    Wake,
    Window(window::Id, window::Event),
    Opened(window::Id),
    Key(keyboard::Event, bool),
    /// Files dropped on the window.
    Dropped(Vec<PathBuf>),
    Dragging(bool),
    None,
}

impl From<Action> for Message {
    fn from(action: Action) -> Self {
        Message::Do(action)
    }
}

type Change = dyn Fn(&mut Model) -> Task + Send + Sync;

/// A change to the model, named for logs.
#[derive(Clone)]
pub struct Edit(&'static str, Arc<Change>);

impl std::fmt::Debug for Edit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The name only: a change may hold what the person typed.
        f.debug_tuple("Edit").field(&self.0).finish()
    }
}

impl Edit {
    pub fn run(&self, model: &mut Model) -> Task {
        (self.1)(model)
    }
}

/// A message that changes the model.
pub fn edit(name: &'static str, change: impl Fn(&mut Model) + Send + Sync + 'static) -> Message {
    Message::Edit(Edit(
        name,
        Arc::new(move |model| {
            change(model);
            Task::none()
        }),
    ))
}

/// A message that changes the model and starts a task, such as moving focus.
pub fn edit_task(
    name: &'static str,
    change: impl Fn(&mut Model) -> Task + Send + Sync + 'static,
) -> Message {
    Message::Edit(Edit(name, Arc::new(change)))
}

pub struct Model {
    pub app: App,
    /// The core's window clock, composer selection and frame commands.
    pub host: Host,
    pub wake: UnboundedSender<Duration>,
    pub(crate) animations: crate::views::message::Animations,
    pub picker_animation: Option<crate::views::picker::Animation>,
    pub editor_preview: Option<widget::image::Handle>,
    pub rendered: Option<crate::views::picture_editor::Rendered>,
    pub size: Size,
    pub focused: bool,
    /// Whether the pointer is in the window, and in the open chat's list.
    /// A message under it is not told when it leaves either one directly.
    pub pointer_inside: bool,
    pub pointer_in_transcript: bool,
    pub maximized: bool,
    pub modifiers: keyboard::Modifiers,
    /// The message editor. `App::composer` follows it after every keystroke.
    pub composer: text_editor::Content,
    /// The composer's text as both the core and the editor last had it.
    pub composer_text: String,
    pub history: crate::views::composer::History,
    /// Whether the message list, not a field, has the keyboard.
    pub list_focused: bool,
    /// How much of the open chat is drawn.
    pub transcript: crate::views::conversation::Transcript,
    /// Editors of the dialogs and pages, by name.
    pub editors: HashMap<&'static str, text_editor::Content>,
    /// Flags of single widgets, such as an open popup, by name.
    pub open: HashSet<String>,
    /// How far each virtualized list is scrolled, and how much of it shows.
    pub scrolled: HashMap<&'static str, Scrolled>,
    /// Free-form values of single widgets, by name.
    pub values: HashMap<&'static str, String>,
    pub qr: Option<(String, widget::qr_code::Data)>,
    /// Decoded frames the views draw, by name.
    pub frames: HashMap<String, Frame>,
    pictures: HashMap<String, Option<PathBuf>>,
    pictures_full: HashMap<String, Option<PathBuf>>,
    wanted: RefCell<HashSet<(String, bool)>>,
    /// Actions views ask for while they draw, such as a download of what
    /// just came into view.
    asked: RefCell<Vec<Action>>,
    /// Downloaded pictures looked at once and found good.
    readable: RefCell<HashSet<PathBuf>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrolled {
    pub offset: f32,
    pub height: f32,
}

/// A picture made here rather than read from a file, with the identity of the
/// pixels it was made from, so an unchanged frame is not uploaded again.
pub struct Frame {
    pub source: std::sync::Weak<cosmiczap_core::RgbaImage>,
    pub handle: widget::image::Handle,
}

const WALLPAPER_FRAME: &str = "chat-wallpaper";

impl Model {
    pub fn new(app: App, host: Host, wake: UnboundedSender<Duration>) -> Self {
        Self {
            app,
            host,
            wake,
            animations: Default::default(),
            picker_animation: None,
            editor_preview: None,
            rendered: None,
            size: Size::new(1100.0, 760.0),
            focused: true,
            pointer_inside: true,
            pointer_in_transcript: false,
            maximized: false,
            modifiers: keyboard::Modifiers::default(),
            composer: text_editor::Content::new(),
            composer_text: String::new(),
            history: crate::views::composer::History::default(),
            list_focused: false,
            transcript: crate::views::conversation::Transcript::default(),
            editors: HashMap::new(),
            open: HashSet::new(),
            values: HashMap::new(),
            scrolled: HashMap::new(),
            qr: None,
            frames: HashMap::new(),
            pictures: HashMap::new(),
            pictures_full: HashMap::new(),
            wanted: RefCell::default(),
            asked: RefCell::default(),
            readable: RefCell::default(),
        }
    }

    /// A message of the interface in the person's language.
    pub fn tr(&self, text: &'static str) -> String {
        crate::tr(self.app.locale, text)
    }

    /// The profile picture of a chat or person, asked for if it is missing.
    pub fn avatar(&self, id: &str) -> Option<&Path> {
        self.picture(id, false)
    }

    pub fn avatar_full(&self, id: &str) -> Option<&Path> {
        self.picture(id, true)
    }

    fn picture(&self, id: &str, full: bool) -> Option<&Path> {
        let known = if full {
            &self.pictures_full
        } else {
            &self.pictures
        };
        self.wanted.borrow_mut().insert((id.to_owned(), full));
        known.get(id)?.as_deref()
    }

    /// Whether a downloaded picture can be drawn. A good one is read once.
    pub fn readable(&self, path: &Path) -> bool {
        if self.readable.borrow().contains(path) {
            return true;
        }
        let good = cosmiczap_core::util::picture_readable(path);
        if good {
            self.readable.borrow_mut().insert(path.to_path_buf());
        }
        good
    }

    /// Queues an action from a view, for the next update. Views are drawn
    /// often: ask only for what the core ignores when it is already under way.
    pub fn ask(&self, action: Action) {
        let mut asked = self.asked.borrow_mut();
        if !asked.contains(&action) {
            asked.push(action);
        }
    }

    /// Whether the last view asked for something the core has to answer.
    pub fn has_asked(&self) -> bool {
        !self.asked.borrow().is_empty()
            || self.wanted.borrow().iter().any(|(id, full)| {
                let known = if *full {
                    &self.pictures_full
                } else {
                    &self.pictures
                };
                !known.contains_key(id)
            })
    }

    /// Hands the core what the last view asked for.
    pub fn take_asked(&mut self) {
        self.app.actions.append(&mut self.asked.borrow_mut());
        for (id, full) in std::mem::take(&mut *self.wanted.borrow_mut()) {
            if full {
                let path = self.app.avatar_full(&id);
                self.pictures_full.insert(id, path);
            } else {
                let path = self.app.avatar(&id);
                self.pictures.insert(id, path);
            }
        }
    }

    /// A replaced window or account must not consume the old decoder inbox.
    pub fn reset_media(&mut self) {
        self.animations = Default::default();
        self.picker_animation = None;
        self.editor_preview = None;
        self.rendered = None;
        self.frames.clear();
    }

    /// Forgets pictures, which belong to one account.
    pub fn forget_pictures(&mut self) {
        self.reset_media();
        self.pictures.clear();
        self.pictures_full.clear();
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.open.contains(name)
    }

    pub fn value(&self, name: &'static str) -> &str {
        self.values.get(name).map_or("", String::as_str)
    }

    pub fn narrow(&self) -> bool {
        self.size.width < crate::NARROW
    }

    pub fn sync_wallpaper(&mut self) {
        if let Some(ready) = self.app.wallpaper().image {
            self.keep_frame(WALLPAPER_FRAME, &ready.pixels);
        } else {
            self.frames.remove(WALLPAPER_FRAME);
        }
    }

    pub fn wallpaper_image(&self) -> Option<widget::image::Handle> {
        self.frames
            .get(WALLPAPER_FRAME)
            .map(|frame| frame.handle.clone())
    }

    /// Keeps a drawn picture for a frame of pixels, uploading it only when
    /// the pixels are not the ones already kept.
    pub fn keep_frame(&mut self, name: &str, image: &Arc<cosmiczap_core::RgbaImage>) {
        let source = Arc::downgrade(image);
        if self
            .frames
            .get(name)
            .is_some_and(|kept| kept.source.ptr_eq(&source))
        {
            return;
        }
        self.frames.insert(
            name.to_owned(),
            Frame {
                source,
                handle: widget::image::Handle::from_rgba(
                    image.width(),
                    image.height(),
                    image.as_raw().clone(),
                ),
            },
        );
    }
}

/// Opens or closes a named popup.
pub fn toggle(name: impl Into<String>) -> Message {
    let name = name.into();
    edit("toggle", move |model| {
        if !model.open.remove(&name) {
            model.open.insert(name.clone());
        }
    })
}

/// Text a widget shows, borrowed from the model or made for it.
pub type Label<'a> = Cow<'a, str>;
