//! Drives the application without drawing it, for a frontend that owns the
//! window and its widgets.
//!
//! [`App`] keeps its clocks, focus requests and window commands in an
//! `egui::Context`. Here that context is never painted: each [`App::host_frame`]
//! runs the state machine once and hands the window's work back as plain data.

use std::time::{Duration, Instant};

use super::{App, ToastKind};
use crate::ui::conversation::composer_id;
pub use fastframe_shell::Headless;

/// The window as the frontend sees it when it asks for a frame.
#[derive(Clone, Copy, Debug)]
pub struct HostInput {
    pub focused: bool,
    pub maximized: bool,
    /// The window's size in logical points.
    pub size: (f32, f32),
    /// The person asked to close the window.
    pub close_requested: bool,
    /// The person typed or pressed something since the last frame.
    pub user_input: bool,
    /// Whether the desktop prefers dark, when it says.
    pub dark: Option<bool>,
}

/// What the window must do after a frame.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowCommand {
    Close,
    Focus,
    Minimize(bool),
    Maximize(bool),
    Fullscreen(bool),
}

#[derive(Clone, Debug, Default)]
pub struct HostOutput {
    pub commands: Vec<WindowCommand>,
    pub copied: Option<String>,
    pub urls: Vec<String>,
    /// When the application wants its next frame, if nothing happens before.
    pub wake_after: Option<Duration>,
}

/// The compatibility state for one window, including its time origin.
/// Frontends own their view state and schedule their own deadlines.
pub struct Host {
    context: egui::Context,
}

// The original offline harness still observes requests through a test window.
#[cfg(any(test, feature = "demo"))]
pub(crate) fn attach_demo_waker(waker: &crate::backend::Waker, ctx: &egui::Context) {
    let ctx = ctx.clone();
    waker.listen(move |delay| {
        if delay.is_zero() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(delay);
        }
    });
}

impl Host {
    pub fn new(
        waker: &crate::backend::Waker,
        wake: impl Fn(Duration) + Send + Sync + 'static,
    ) -> Self {
        let context = egui::Context::default();
        let wake = std::sync::Arc::new(wake);
        let events = wake.clone();
        waker.listen(move |delay| events(delay));
        context.set_request_repaint_callback(move |info| wake(info.delay));
        Self { context }
    }

    pub fn attach(&self, app: &mut App) {
        app.attach(&self.context);
    }

    /// Jump highlights must use the same clock as the core that starts them.
    pub fn time(&self) -> f64 {
        self.context.input(|input| input.time)
    }
}

impl App {
    /// Whether a hidden start can stay hidden: only with a tray to come back
    /// from.
    pub fn host_start_hidden(&mut self) -> bool {
        fastframe_shell::Resident::start_hidden(self)
    }

    /// Runs one frame for an open window.
    pub fn host_frame(&mut self, host: &Host, input: HostInput) -> HostOutput {
        let ctx = &host.context;
        let raw = raw_input(&input);
        let output = ctx.run_pass(raw, |ctx| {
            self.background_frame(ctx);
            self.window_logic(ctx);
            self.host_window(ctx, &input);
        });
        // The window is up: the accounts, one just added included, may connect.
        self.start_backends();
        collect(output)
    }

    /// Runs one frame while no window is open. Says whether to stay hidden,
    /// open a window, or quit.
    pub fn host_headless(&mut self, host: &Host) -> fastframe_shell::Headless {
        let ctx = &host.context;
        let mut answer = fastframe_shell::Headless::Wait;
        let input = HostInput {
            focused: false,
            maximized: false,
            size: (1.0, 1.0),
            close_requested: false,
            user_input: false,
            dark: None,
        };
        let output = ctx.run_pass(raw_input(&input), |ctx| {
            answer = fastframe_shell::Resident::headless_frame(self, ctx);
        });
        collect(output);
        answer
    }

    /// The composer's selection in characters: where it is anchored and where
    /// the caret is. The core keeps it in its context, where the actions that
    /// insert and format text look for it.
    pub fn composer_selection(host: &Host) -> Option<(usize, usize)> {
        let ctx = &host.context;
        let range = egui::TextEdit::load_state(ctx, composer_id())?
            .cursor
            .char_range()?;
        Some((range.secondary.index.0, range.primary.index.0))
    }

    pub fn set_composer_selection(host: &Host, anchor: usize, caret: usize) {
        let ctx = &host.context;
        let mut state = egui::TextEdit::load_state(ctx, composer_id()).unwrap_or_default();
        let range = egui::text::CCursorRange::two(
            egui::text::CCursor::new(anchor),
            egui::text::CCursor::new(caret),
        );
        state.cursor.set_char_range(Some(range));
        egui::TextEdit::store_state(ctx, composer_id(), state);
    }

    /// Whether files or a picture may be staged for the open chat now.
    fn can_stage(&self) -> bool {
        self.chat_view()
            && self.dialog.is_none()
            && self.image_preview.is_none()
            && self.recording.is_none()
            && self.camera.is_none()
            && !self.app_lock.is_locked()
            && self
                .current_chat()
                .is_some_and(crate::model::Chat::can_send)
    }

    /// Stages files from the clipboard. `false` when the open chat takes none.
    pub fn host_stage_files(&mut self, host: &Host, paths: Vec<std::path::PathBuf>) -> bool {
        let ctx = &host.context;
        let staged = !paths.is_empty() && self.can_stage();
        if staged {
            self.stage_clipboard(ctx, super::ClipboardPaste::Files(paths));
        }
        staged
    }

    /// Stages an encoded picture from the clipboard, read within the limits
    /// every picture from outside is read with.
    pub fn host_stage_picture(&mut self, host: &Host, encoded: &[u8]) -> bool {
        let ctx = &host.context;
        if !self.can_stage() {
            return false;
        }
        let Ok(picture) = crate::bounded_image::decode_photo(encoded) else {
            return false;
        };
        let rgba = picture.to_rgba8();
        self.stage_clipboard(
            ctx,
            super::ClipboardPaste::Image {
                width: rgba.width() as usize,
                height: rgba.height() as usize,
                rgba: rgba.into_raw(),
            },
        );
        true
    }

    /// Pastes as the core reads the clipboard, for a window system that hands
    /// the window nothing: stages files or a picture, else returns the text.
    pub fn host_paste(&mut self, host: &Host) -> Option<String> {
        let ctx = &host.context;
        if self.app_lock.is_locked() {
            return None;
        }
        let clipboard = self.clipboard_reader.clone();
        if self.can_stage()
            && let Ok(contents) =
                super::clipboard_contents(|| clipboard.files(), || clipboard.image())
        {
            self.stage_clipboard(ctx, contents);
            return None;
        }
        clipboard.text().filter(|text| !text.is_empty())
    }

    /// The part of [`App::frame_ui`] that decides rather than draws.
    fn host_window(&mut self, ctx: &egui::Context, input: &HostInput) {
        if std::mem::take(&mut self.wants_focus) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.settle_pending_reply();
        self.reveal_theme_changes = false;
        self.apply_theme(ctx);
        if input.user_input {
            self.app_lock.note_input();
        }
        let locked = self.app_lock.is_locked();
        let focused = input.focused && !locked;
        let regained = focused && !self.window_focused;
        let first_touch = (self.launch_untouched && !locked && input.user_input)
            .then(|| (self.account().id.clone(), self.open_chat.clone()));
        if regained
            && !self.launch_untouched
            && self.chat_view()
            && let Some(open) = self.open_chat.clone()
            && self.chat(&open).is_some_and(|chat| chat.unread > 0)
        {
            self.mark_read(&open);
        }
        self.window_focused = focused;
        self.report_presence();
        self.refresh_all_unread();
        self.apply_actions(ctx);
        if let Some(reopened) = first_touch {
            self.launch_touched(&reopened);
        }
        if !locked && let Some(wait) = self.watch_link_preview(ctx.input(|input| input.time)) {
            ctx.request_repaint_after(wait);
        }
        if self
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Info)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

fn raw_input(input: &HostInput) -> egui::RawInput {
    static STARTED: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(input.size.0, input.size.1));
    let mut raw = egui::RawInput {
        screen_rect: Some(rect),
        time: Some(STARTED.elapsed().as_secs_f64()),
        focused: input.focused,
        system_theme: input.dark.map(|dark| {
            if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            }
        }),
        ..Default::default()
    };
    let viewport = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.focused = Some(input.focused);
    viewport.maximized = Some(input.maximized);
    viewport.inner_rect = Some(rect);
    if input.close_requested {
        viewport.events.push(egui::ViewportEvent::Close);
    }
    raw
}

fn collect(mut output: egui::FullOutput) -> HostOutput {
    // Nothing paints this context, so its textures are let go on purpose.
    output.textures_delta.clear();
    let mut result = HostOutput::default();
    for command in output.platform_output.commands {
        match command {
            egui::OutputCommand::CopyText(text) => result.copied = Some(text),
            egui::OutputCommand::OpenUrl(open) => result.urls.push(open.url),
            _ => {}
        }
    }
    if let Some(viewport) = output.viewport_output.get(&egui::ViewportId::ROOT) {
        for command in &viewport.commands {
            use egui::ViewportCommand as V;
            result.commands.push(match command {
                V::Close => WindowCommand::Close,
                V::Focus => WindowCommand::Focus,
                V::Minimized(on) => WindowCommand::Minimize(*on),
                V::Maximized(on) => WindowCommand::Maximize(*on),
                V::Fullscreen(on) => WindowCommand::Fullscreen(*on),
                _ => continue,
            });
        }
        result.wake_after =
            (viewport.repaint_delay < Duration::from_secs(3600)).then_some(viewport.repaint_delay);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Page};

    fn input() -> HostInput {
        HostInput {
            focused: true,
            maximized: false,
            size: (1000.0, 700.0),
            close_requested: false,
            user_input: false,
            dark: Some(true),
        }
    }

    fn app() -> (
        tempfile::TempDir,
        App,
        std::sync::mpsc::Sender<crate::backend::Event>,
    ) {
        let root = tempfile::tempdir().unwrap();
        let dirs = crate::paths::AppDirs::under(root.path());
        dirs.ensure().unwrap();
        let (app, events) = App::headless(dirs, crate::settings::Settings::default());
        (root, app, events)
    }

    #[test]
    fn selection_is_local_to_the_window() {
        let waker = crate::backend::Waker::default();
        let old = Host::new(&waker, |_| {});
        App::set_composer_selection(&old, 7, 2);
        assert_eq!(App::composer_selection(&old), Some((7, 2)));
        let new = Host::new(&waker, |_| {});
        assert_eq!(App::composer_selection(&new), None);
    }

    #[test]
    fn a_frame_applies_queued_actions_without_drawing() {
        let (_root, mut app, _events) = app();
        let ctx = Host::new(&app.waker, |_| {});
        ctx.attach(&mut app);
        app.actions.push(Action::Open(Page::Settings));
        app.host_frame(&ctx, input());
        assert_eq!(app.page, Page::Settings);
        assert!(app.actions.is_empty());
    }

    /// Nothing else lets a backend open its archive and connect: without this
    /// the window says it is connecting for ever.
    #[test]
    fn the_first_frame_lets_the_backend_start() {
        let (_root, mut app, _events) = app();
        let (backend, mut started) = crate::backend::Backend::detached_with_startup();
        app.accounts[0].backend = backend;
        let ctx = Host::new(&app.waker, |_| {});
        ctx.attach(&mut app);
        assert!(started.try_recv().is_err(), "not before a frame");
        app.host_frame(&ctx, input());
        assert_eq!(started.try_recv(), Ok(()));
    }

    #[test]
    fn copied_text_and_quit_reach_the_window() {
        let (_root, mut app, _events) = app();
        let ctx = Host::new(&app.waker, |_| {});
        ctx.attach(&mut app);
        app.actions.push(Action::CopyText("hello".into()));
        assert_eq!(
            app.host_frame(&ctx, input()).copied.as_deref(),
            Some("hello")
        );
        app.actions.push(Action::Quit);
        let output = app.host_frame(&ctx, input());
        assert!(output.commands.contains(&WindowCommand::Close));
        assert!(app.quit_requested);
    }
}
