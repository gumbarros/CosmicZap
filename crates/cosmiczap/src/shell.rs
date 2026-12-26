//! The COSMIC application: windows, frames of the core, and routing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmic::app::Core;
use cosmic::iced::{Subscription, event, keyboard, mouse, window};
use cosmic::{Application, ApplicationExt as _};
use cosmiczap_core::app::App;
use cosmiczap_core::app::host::{self, HostInput, WindowCommand};
use cosmiczap_core::backend::Waker;
use cosmiczap_core::model::Action;
use futures_util::SinkExt as _;
use tokio::sync::mpsc;

use crate::model::{Element, Message, Model, Task};
use crate::{keys, look, views};

/// Frames the core asks for in a row come no faster than this.
const FRAME: Duration = Duration::from_millis(15);

type Wakes = Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Duration>>>;

pub struct Flags {
    pub app: App,
    pub waker: Waker,
    pub start_hidden: bool,
    pub initial_size: cosmic::iced::Size,
    #[cfg(feature = "demo")]
    pub shot: Option<(std::path::PathBuf, Duration)>,
}

pub struct Shell {
    core: Core,
    model: Model,
    waker: Waker,
    window: Option<window::Id>,
    wakes: Wakes,
    wake: mpsc::UnboundedSender<Duration>,
    theme: Option<ThemeKey>,
    zoom: f32,
    title: String,
    account: Option<cosmiczap_core::model::AccountId>,
    #[cfg(feature = "demo")]
    shot: Option<(std::path::PathBuf, Duration)>,
}

/// What decides the theme, so it is set only when one of these changes.
type ThemeKey = (
    cosmiczap_core::settings::ThemeChoice,
    Option<String>,
    cosmiczap_core::theme::Palette,
);

fn new_host(waker: &Waker, wake: &mpsc::UnboundedSender<Duration>) -> host::Host {
    let wake = wake.clone();
    host::Host::new(waker, move |delay| {
        let _ = wake.send(delay);
    })
}

/// Turns the core's requests for a frame into messages: the soonest one wins,
/// and requests for "now" are spaced by [`FRAME`].
fn wake_stream(wakes: &Wakes) -> impl futures_util::Stream<Item = Message> + use<> {
    let wakes = wakes.clone();
    cosmic::iced::stream::channel(4, async move |mut output| {
        let mut wakes = wakes.lock().await;
        let mut due: Option<Instant> = None;
        let mut last = Instant::now() - FRAME;
        loop {
            let wait = due.map(|due| due.saturating_duration_since(Instant::now()));
            tokio::select! {
                asked = wakes.recv() => {
                    let Some(delay) = asked else { return };
                    // Asked for "never": nothing to wait for.
                    if let Some(at) = Instant::now().checked_add(delay.min(Duration::from_secs(86_400))) {
                        let at = at.max(last + FRAME);
                        due = Some(due.map_or(at, |due| due.min(at)));
                    }
                }
                () = tokio::time::sleep(wait.unwrap_or(Duration::MAX)), if wait.is_some() => {
                    due = None;
                    last = Instant::now();
                    if output.send(Message::Wake).await.is_err() {
                        return;
                    }
                }
            }
        }
    })
}

struct WakeKey(Wakes);

impl std::hash::Hash for WakeKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        "core-wakes".hash(state);
    }
}

fn listen(event: event::Event, status: event::Status, id: window::Id) -> Option<Message> {
    match event {
        event::Event::Window(event) => match event {
            window::Event::RedrawRequested(_) | window::Event::Moved(_) => None,
            window::Event::FileHovered(_) => Some(Message::Dragging(true)),
            window::Event::FilesHoveredLeft => Some(Message::Dragging(false)),
            window::Event::FileDropped(paths) => Some(Message::Dropped(paths)),
            event => Some(Message::Window(id, event)),
        },
        event::Event::Keyboard(event @ keyboard::Event::KeyPressed { .. })
        | event::Event::Keyboard(event @ keyboard::Event::ModifiersChanged(_)) => {
            Some(Message::Key(event, status == event::Status::Captured))
        }
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => {
            Some(history(Action::NavigateBack))
        }
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => {
            Some(history(Action::NavigateForward))
        }
        event::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::PointerUp)
        }
        event::Event::Mouse(mouse::Event::CursorEntered) => Some(Message::PointerInside(true)),
        event::Event::Mouse(mouse::Event::CursorLeft) => Some(Message::PointerInside(false)),
        _ => None,
    }
}

/// The mouse's side buttons walk the places visited, unless something covers
/// the window or waits for an answer.
fn history(action: Action) -> Message {
    crate::model::edit("walk history", move |model| {
        let app = &mut model.app;
        if !app.app_lock.is_locked()
            && model.open.is_empty()
            && app.image_preview.is_none()
            && app.camera.is_none()
            && app.picture_edit.is_none()
            && app.sticker_view.is_none()
            && app.dialog.is_none()
            && !app.show_update
            && app.picker.is_none()
            && app.reaction_target.is_none()
            && app.recording.is_none()
            && app.selection.is_none()
        {
            app.actions.push(action.clone());
        }
    })
}

/// Keeps libcosmic's own navigation bar off. The rail stands in for it, and
/// while it counts as open, even empty, libcosmic moves the content 8 pixels
/// right, out of line with the header's sidebar button. A window that was
/// narrow and becomes wide has it on again.
fn without_nav_bar(core: &mut Core) {
    if core.nav_bar_active() {
        core.nav_bar_set_toggled(false);
    }
}

impl Application for Shell {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = crate::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, flags: Flags) -> (Self, Task) {
        let (wake, wakes) = mpsc::unbounded_channel();
        let host = new_host(&flags.waker, &wake);
        core.window.use_template = true;
        core.window.show_maximize = true;
        without_nav_bar(&mut core);
        let window = (!flags.start_hidden)
            .then(|| core.main_window_id())
            .flatten();
        let mut model = Model::new(flags.app, host, wake.clone());
        model.size = flags.initial_size;
        if window.is_some() {
            model.host.attach(&mut model.app);
        }
        let mut shell = Self {
            core,
            model,
            waker: flags.waker,
            window,
            wakes: Arc::new(tokio::sync::Mutex::new(wakes)),
            wake,
            theme: None,
            zoom: 1.0,
            title: String::new(),
            account: None,
            #[cfg(feature = "demo")]
            shot: flags.shot,
        };
        let mut tasks = vec![shell.frame(false, false)];
        if let Some(id) = shell.window {
            tasks.push(shell.set_window_title(crate::NAME.to_owned(), id));
        }
        #[cfg(feature = "demo")]
        if let Some((path, delay)) = shell.shot.clone()
            && let Some(id) = shell.window
        {
            tasks.push(crate::shot::take(id, path, delay));
        }
        (shell, Task::batch(tasks))
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run_with(WakeKey(self.wakes.clone()), |key| wake_stream(&key.0)),
            event::listen_with(listen),
        ])
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        (Some(id) == self.window).then_some(Message::Window(id, window::Event::CloseRequested))
    }

    fn on_escape(&mut self) -> Task {
        // Escape comes through the keyboard subscription, once.
        Task::none()
    }

    fn system_theme_update(
        &mut self,
        _keys: &[&'static str],
        _new: &cosmic::cosmic_theme::Theme,
    ) -> Task {
        self.theme = None;
        self.frame(false, false)
    }

    fn system_theme_mode_update(
        &mut self,
        _keys: &[&'static str],
        _new: &cosmic::cosmic_theme::ThemeMode,
    ) -> Task {
        self.theme = None;
        self.frame(false, false)
    }

    fn update(&mut self, message: Message) -> Task {
        let mut user_input = true;
        let mut close = false;
        let task = match message {
            Message::Wake => {
                user_input = false;
                Task::none()
            }
            Message::Window(id, event) => {
                if Some(id) != self.window {
                    return Task::none();
                }
                user_input = false;
                match event {
                    window::Event::Focused => self.model.focused = true,
                    window::Event::Unfocused => self.model.focused = false,
                    window::Event::Opened { size, .. } | window::Event::Resized(size) => {
                        self.model.size = size;
                        self.model.maximized = self.core.window.is_maximized;
                    }
                    window::Event::CloseRequested => close = true,
                    window::Event::Closed => return self.window_gone(),
                    _ => return Task::none(),
                }
                Task::none()
            }
            Message::Opened(id) => {
                self.core.set_main_window_id(Some(id));
                self.window = Some(id);
                self.title.clear();
                Task::none()
            }
            Message::PointerInside(inside) => {
                self.model.pointer_inside = inside;
                return Task::none();
            }
            Message::PointerUp => {
                // Only a sweep over messages waits for the button.
                if self.model.values.remove(views::message::SWEEP).is_none() {
                    return Task::none();
                }
                self.model.app.actions.push(Action::EndSweep);
                Task::none()
            }
            message => self.apply(message),
        };
        Task::batch([task, self.frame(user_input, close)])
    }

    fn header_start(&self) -> Vec<Element<'_>> {
        views::header_start(&self.model)
    }

    fn header_center(&self) -> Vec<Element<'_>> {
        views::header_center(&self.model)
    }

    fn header_end(&self) -> Vec<Element<'_>> {
        views::header_end(&self.model)
    }

    fn dialog(&self) -> Option<Element<'_>> {
        views::dialog(&self.model)
    }

    fn view(&self) -> Element<'_> {
        let view = views::view(&self.model);
        // What the view found missing is asked for in the next frame.
        if self.model.has_asked() {
            let _ = self.wake.send(Duration::ZERO);
        }
        view
    }

    fn view_window(&self, _id: window::Id) -> Element<'_> {
        cosmic::widget::space().into()
    }
}

impl Shell {
    fn apply(&mut self, message: Message) -> Task {
        match message {
            Message::Do(action) => {
                self.model.app.actions.push(action);
                Task::none()
            }
            Message::Edit(edit) => edit.run(&mut self.model),
            Message::Batch(messages) => {
                Task::batch(messages.into_iter().map(|message| self.apply(message)))
            }
            Message::Composer(action) => views::composer::act(&mut self.model, action),
            Message::Key(event, captured) => keys::handle(&mut self.model, event, captured),
            Message::Dropped(paths) => {
                self.model.app.dropping = false;
                if !self.model.app.app_lock.is_locked() && self.model.app.camera.is_none() {
                    self.model
                        .app
                        .actions
                        .push(cosmiczap_core::model::Action::SendFiles(paths));
                }
                Task::none()
            }
            Message::Dragging(over) => {
                self.model.app.dropping = over && !self.model.app.app_lock.is_locked();
                Task::none()
            }
            Message::PointerUp
            | Message::PointerInside(_)
            | Message::Wake
            | Message::Window(..)
            | Message::Opened(_)
            | Message::None => Task::none(),
        }
    }

    /// Runs the core once and does what it asks of the window.
    fn frame(&mut self, user_input: bool, close_requested: bool) -> Task {
        self.model.take_asked();
        without_nav_bar(&mut self.core);
        let Some(window) = self.window else {
            return self.headless();
        };
        let input = HostInput {
            focused: self.model.focused,
            maximized: self.core.window.is_maximized,
            size: (self.model.size.width, self.model.size.height),
            narrow: self.model.narrow(),
            close_requested,
            user_input,
            dark: Some(self.core.system_is_dark()),
        };
        let output = self.model.app.host_frame(&self.model.host, input);
        let mut tasks = Vec::new();
        if let Some(text) = output.copied {
            tasks.push(cosmic::iced::clipboard::write(text));
        }
        for url in output.urls {
            crate::open_url(&url);
        }
        let mut closing = false;
        for command in output.commands {
            tasks.push(match command {
                WindowCommand::Close => {
                    closing = true;
                    continue;
                }
                WindowCommand::Focus => window::gain_focus(window),
                WindowCommand::Minimize(on) => window::minimize(window, on),
                WindowCommand::Maximize(on) => window::maximize(window, on),
                WindowCommand::Fullscreen(on) => window::set_mode(
                    window,
                    if on {
                        window::Mode::Fullscreen
                    } else {
                        window::Mode::Windowed
                    },
                ),
            });
        }
        if closing || close_requested {
            tasks.push(self.close(window));
            return Task::batch(tasks);
        }
        tasks.push(self.appearance(window));
        tasks.push(views::settle(&mut self.model));
        if !self.model.app.actions.is_empty() {
            let _ = self.wake.send(Duration::ZERO);
        }
        Task::batch(tasks)
    }

    fn appearance(&mut self, window: window::Id) -> Task {
        let mut tasks = Vec::new();
        let app = &self.model.app;
        let key = (
            app.settings.theme,
            app.settings.custom_theme.clone(),
            app.palette,
        );
        if self.theme.as_ref() != Some(&key) {
            self.theme = Some(key);
            tasks.push(cosmic::command::set_theme(look::theme(&self.model)));
        }
        let app = &self.model.app;
        if (self.zoom - app.settings.zoom).abs() > f32::EPSILON {
            self.zoom = app.settings.zoom;
            tasks.push(cosmic::command::set_scaling_factor(
                self.zoom * self.core.scale_factor(),
            ));
        }
        let account = app.account().id.clone();
        if self.account.as_ref() != Some(&account) {
            self.account = Some(account);
            self.model.forget_pictures();
        }
        let unread = self.model.app.unread_chat_count_everywhere();
        let title = if unread > 0 && !self.model.app.app_lock.is_locked() {
            format!("({unread}) {}", crate::NAME)
        } else {
            crate::NAME.to_owned()
        };
        if self.title != title {
            self.title.clone_from(&title);
            tasks.push(self.set_window_title(title, window));
        }
        Task::batch(tasks)
    }

    /// Closes the window: for good, or into the background when the person
    /// keeps the application running.
    fn close(&mut self, window: window::Id) -> Task {
        self.model.app.save_state();
        use host::Closed;
        match self.model.app.closed() {
            Closed::Quit => {
                self.model.app.shutdown();
                cosmic::iced::exit()
            }
            Closed::Hide => Task::batch([window::close(window), self.window_gone()]),
            Closed::Reopen => {
                self.clear_window();
                Task::batch([window::close(window), self.open()])
            }
        }
    }

    fn clear_window(&mut self) {
        self.window = None;
        self.core.set_main_window_id(None);
        self.model.app.window_gone();
    }

    fn window_gone(&mut self) -> Task {
        if self.window.is_none() {
            return Task::none();
        }
        self.clear_window();
        self.headless()
    }

    /// Runs the core while no window is open.
    fn headless(&mut self) -> Task {
        use cosmiczap_core::app::host::Headless;
        match self.model.app.host_headless(&self.model.host) {
            Headless::Wait => Task::none(),
            Headless::Quit => {
                self.model.app.shutdown();
                cosmic::iced::exit()
            }
            Headless::Show => self.open(),
        }
    }

    fn open(&mut self) -> Task {
        // Each window has its own composer selection and frame state.
        self.model.host = new_host(&self.waker, &self.wake);
        self.model.reset_media();
        self.model.host.attach(&mut self.model.app);
        let settings = crate::window_settings(&self.model.app.settings);
        self.model.size = settings.size;
        let (id, open) = window::open(settings);
        self.core.set_main_window_id(Some(id));
        self.window = Some(id);
        self.model.focused = true;
        self.theme = None;
        self.title.clear();
        open.map(|id| cosmic::Action::App(Message::Opened(id)))
    }
}
