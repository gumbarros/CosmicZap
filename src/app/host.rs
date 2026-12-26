//! Drives the application without drawing it, for a frontend that owns the
//! window and its widgets.
//!
//! Each [`App::host_frame`] advances the state machine once and hands the
//! window its commands and next deadline.

use std::time::{Duration, Instant};

use super::{App, ToastKind};
use std::cell::{Cell, RefCell};

use crate::settings::ThemeChoice;
use crate::theme::Palette;
/// What the event loop should do while the application has no window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Headless {
    Wait,
    Show,
    Quit,
}

pub(super) mod raise;

/// What happens when the frontend closes the current window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    Hide,
    Reopen,
    Quit,
}

/// The window as the frontend sees it when it asks for a frame.
#[derive(Clone, Copy, Debug)]
pub struct HostInput {
    pub focused: bool,
    pub maximized: bool,
    /// The window's size in logical points.
    pub size: (f32, f32),
    /// The frontend currently shows the list and the conversation one at a time.
    pub narrow: bool,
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

/// Window-local input, clock and effects for the native frontend.
pub struct Host {
    input: Cell<HostInput>,
    frame: Cell<u64>,
    time: Cell<f64>,
    selection: Cell<Option<(usize, usize)>>,
    selection_changed: Cell<bool>,
    output: RefCell<HostOutput>,
    wake: std::sync::Arc<dyn Fn(Duration) + Send + Sync>,
}

const HIDDEN: HostInput = HostInput {
    focused: false,
    maximized: false,
    size: (1.0, 1.0),
    narrow: true,
    close_requested: false,
    user_input: false,
    dark: None,
};

impl Host {
    pub fn new(
        waker: &crate::backend::Waker,
        wake: impl Fn(Duration) + Send + Sync + 'static,
    ) -> Self {
        let wake = std::sync::Arc::new(wake);
        let events = wake.clone();
        waker.listen(move |delay| events(delay));
        Self {
            input: Cell::new(HIDDEN),
            frame: Cell::new(0),
            time: Cell::new(0.0),
            selection: Cell::new(None),
            selection_changed: Cell::new(false),
            output: RefCell::default(),
            wake,
        }
    }

    pub fn attach(&self, app: &mut App) {
        #[cfg(any(test, feature = "demo"))]
        for account in &app.accounts {
            let wake = self.wake.clone();
            account
                .backend
                .demo_waker()
                .listen(move |delay| wake(delay));
        }
        #[cfg(target_os = "macos")]
        {
            let wake = self.wake.clone();
            crate::macos::attach_native(app.locale, move || wake(Duration::ZERO));
        }
        app.attach_window();
    }

    fn begin(&self, input: HostInput) {
        static STARTED: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        self.input.set(input);
        self.time.set(STARTED.elapsed().as_secs_f64());
        self.frame.set(self.frame.get() + 1);
    }

    fn finish(&self) -> HostOutput {
        let output = self.output.take();
        if let Some(delay) = output.wake_after {
            (self.wake)(delay);
        }
        output
    }

    /// Jump highlights use the same clock as the core that starts them.
    pub fn time(&self) -> f64 {
        self.time.get()
    }

    pub(super) fn focused(&self) -> bool {
        self.input.get().focused
    }

    pub(super) fn number(&self) -> u64 {
        self.frame.get()
    }

    pub(super) fn narrow(&self) -> bool {
        self.input.get().narrow
    }

    pub(super) fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO);
    }

    pub(super) fn request_repaint_after(&self, delay: Duration) {
        let next = &mut self.output.borrow_mut().wake_after;
        *next = Some(next.map_or(delay, |current| current.min(delay)));
    }

    pub(super) fn send_window_command(&self, command: WindowCommand) {
        self.output.borrow_mut().commands.push(command);
    }

    pub(super) fn copy_text(&self, text: String) {
        self.output.borrow_mut().copied = Some(text);
    }

    pub(super) fn open_url(&self, url: String) {
        self.output.borrow_mut().urls.push(url);
    }

    pub(super) fn composer_selection(&self) -> Option<(usize, usize)> {
        self.selection.get()
    }

    pub(super) fn set_composer_selection(&self, anchor: usize, caret: usize) {
        self.selection.set(Some((anchor, caret)));
        self.selection_changed.set(true);
    }
}

#[cfg(test)]
impl Default for Host {
    fn default() -> Self {
        let host = Self::new(&crate::backend::Waker::default(), |_| {});
        host.input.set(HostInput {
            focused: true,
            ..HIDDEN
        });
        host
    }
}

impl App {
    pub fn closed(&self) -> Closed {
        if self.quit_requested {
            Closed::Quit
        } else if self.reopen {
            Closed::Reopen
        } else if self.hide_intent {
            Closed::Hide
        } else {
            Closed::Quit
        }
    }

    /// A hidden start needs a tray. If the panel is still starting, wait for
    /// its tray watcher before opening the window.
    pub fn host_start_hidden(&mut self) -> bool {
        if !self.has_tray() || !self.settings.keep_running_in_background {
            return false;
        }
        if !self.tray_shown() {
            self.tray_wait = Some(Instant::now() + super::TRAY_WAIT);
        }
        self.start_hidden();
        true
    }

    /// Runs one frame for an open window.
    pub fn host_frame(&mut self, host: &Host, input: HostInput) -> HostOutput {
        host.begin(input);
        self.background_step(host);
        self.sync_native_window(host, input);
        self.host_window(host, &input);
        // The window is up: the accounts, one just added included, may connect.
        self.start_backends();
        if let Some(delay) = self.next_clock_deadline(Instant::now()) {
            host.request_repaint_after(delay);
        }
        host.finish()
    }

    /// Runs one frame while no window is open.
    pub fn host_headless(&mut self, host: &Host) -> Headless {
        host.begin(HIDDEN);
        let answer = self.headless_step(host);
        host.finish();
        answer
    }

    pub fn composer_selection(host: &Host) -> Option<(usize, usize)> {
        host.selection.get()
    }

    /// Takes a cursor change requested by a model action, even when the
    /// action left the text alone.
    pub fn take_composer_selection_change(host: &Host) -> Option<(usize, usize)> {
        if host.selection_changed.replace(false) {
            host.selection.get()
        } else {
            None
        }
    }

    pub fn set_composer_selection(host: &Host, anchor: usize, caret: usize) {
        host.selection.set(Some((anchor, caret)));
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
    pub fn host_stage_files(&mut self, paths: Vec<std::path::PathBuf>) -> bool {
        let staged = !paths.is_empty() && self.can_stage();
        if staged {
            self.stage_clipboard(super::ClipboardPaste::Files(paths));
        }
        staged
    }

    /// Stages an encoded picture from the clipboard, read within the limits
    /// every picture from outside is read with.
    pub fn host_stage_picture(&mut self, encoded: &[u8]) -> bool {
        if !self.can_stage() {
            return false;
        }
        let Ok(picture) = crate::bounded_image::decode_photo(encoded) else {
            return false;
        };
        let rgba = picture.to_rgba8();
        self.stage_clipboard(super::ClipboardPaste::Image {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            rgba: rgba.into_raw(),
        });
        true
    }

    /// Pastes as the core reads the clipboard, for a window system that hands
    /// the window nothing: stages files or a picture, else returns the text.
    pub fn host_paste(&mut self) -> Option<String> {
        if self.app_lock.is_locked() {
            return None;
        }
        let clipboard = self.clipboard_reader.clone();
        if self.can_stage()
            && let Ok(contents) =
                super::clipboard_contents(|| clipboard.files(), || clipboard.image())
        {
            self.stage_clipboard(contents);
            return None;
        }
        clipboard.text().filter(|text| !text.is_empty())
    }

    pub(super) fn apply_frame_theme(&mut self, host: &Host) {
        let system_dark = host.input.get().dark.unwrap_or_else(|| {
            #[cfg(target_os = "linux")]
            if let Some(dark) = self
                .system_appearance
                .as_ref()
                .and_then(crate::appearance::SystemAppearance::dark)
            {
                return dark;
            }
            true
        });
        self.palette =
            self.settings
                .cached_palette()
                .unwrap_or_else(|| match self.settings.theme {
                    ThemeChoice::Dark => Palette::dark(),
                    ThemeChoice::Light => Palette::light(),
                    ThemeChoice::Messages if system_dark => Palette::messages(),
                    ThemeChoice::Messages => Palette::messages_light(),
                    ThemeChoice::System if system_dark => Palette::dark(),
                    ThemeChoice::System => Palette::light(),
                });
    }

    fn sync_native_window(&mut self, frame: &Host, input: HostInput) {
        if input.close_requested {
            self.note_close_requested();
        }
        if let Some(pending) = &mut self.pending_maximize {
            match pending.step(Some(input.maximized), frame.number() > 1, Instant::now()) {
                super::MaximizeStep::Done => self.pending_maximize = None,
                super::MaximizeStep::Ask => {
                    frame.send_window_command(WindowCommand::Maximize(true));
                    frame.request_repaint_after(super::PendingMaximize::RETRY);
                    return;
                }
                super::MaximizeStep::Wait(delay) => {
                    frame.request_repaint_after(delay);
                    return;
                }
            }
        }
        if !self.call_fullscreen {
            self.remember_window(Some(input.size.into()), None, Some(input.maximized));
        }
    }

    pub(super) fn remember_window(
        &mut self,
        size: Option<[f32; 2]>,
        position: Option<[f32; 2]>,
        maximized: Option<bool>,
    ) {
        let mut geometry = self.settings.window_geometry();
        if geometry.remember(size, position, maximized) {
            self.settings.set_window_geometry(geometry);
            self.mark_settings_dirty();
        }
    }

    /// Handles focus, read receipts and delayed UI work for the open window.
    fn host_window(&mut self, ctx: &Host, input: &HostInput) {
        if std::mem::take(&mut self.wants_focus) {
            ctx.send_window_command(WindowCommand::Focus);
        }
        self.settle_pending_reply();
        self.apply_frame_theme(ctx);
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
        self.apply_frame_actions(ctx);
        if let Some(reopened) = first_touch {
            self.launch_touched(&reopened);
        }
        if !locked && let Some(wait) = self.watch_link_preview(ctx.time()) {
            ctx.request_repaint_after(wait);
        }
        self.announcer.settle(!self.app_lock.is_locked());
        if self
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Info)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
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
            narrow: false,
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

    #[test]
    fn a_picked_wallpaper_decodes_without_more_user_input() {
        let (root, mut app, events) = app();
        let wallpaper = root.path().join("picked-wallpaper.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([12, 34, 56, 255]))
            .save(&wallpaper)
            .unwrap();
        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let ctx = Host::new(&app.waker, move |delay| {
            let _ = wake_tx.send(delay);
        });
        ctx.attach(&mut app);

        events
            .send(crate::backend::Event::WallpaperImagePicked(Ok(
                wallpaper.clone()
            )))
            .unwrap();
        app.host_frame(&ctx, input());

        // The decoder's completion wake is the only reason another frame is
        // requested. There is no keyboard, pointer, or backend input after the
        // picker result.
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.wallpaper_image.ready().is_none() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "picked image decoder did not finish");
            wake_rx.recv_timeout(remaining).unwrap();
            app.host_frame(&ctx, input());
        }

        let ready = app.wallpaper_image.ready().unwrap();
        assert_eq!(ready.pixels.dimensions(), (2, 2));
        assert_eq!(ready.pixels.get_pixel(0, 0).0, [12, 34, 56, 255]);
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
    fn headless_deadlines_wake_the_loop() {
        let (_root, mut app, _events) = app();
        app.start_hidden();
        app.tray_wait = Some(Instant::now() + Duration::from_secs(30));
        let (send, receive) = std::sync::mpsc::channel();
        let host = Host::new(&app.waker, move |delay| {
            let _ = send.send(delay);
        });

        assert_eq!(app.host_headless(&host), Headless::Wait);
        assert!(
            receive
                .try_iter()
                .any(|delay| (Duration::from_secs(20)..=Duration::from_secs(30)).contains(&delay))
        );
        app.tray_wait = Some(Instant::now());
        assert_eq!(app.host_headless(&host), Headless::Show);
    }

    #[test]
    fn a_show_action_opens_a_window_after_a_hidden_start() {
        let (_root, mut app, _events) = app();
        let host = Host::new(&app.waker, |_| {});
        app.start_hidden();
        app.actions.push(Action::ShowWindow);

        assert_eq!(app.host_headless(&host), Headless::Show);
    }

    #[test]
    fn a_frame_updates_selection_without_changing_the_draft() {
        let (_root, mut app, _events) = app();
        let host = Host::new(&app.waker, |_| {});
        host.attach(&mut app);
        app.composer = "a🙂b".into();
        App::set_composer_selection(&host, 2, 2);

        app.actions.push(Action::SelectComposerAll);
        app.host_frame(&host, input());
        assert_eq!(app.composer, "a🙂b");
        assert_eq!(App::composer_selection(&host), Some((0, 3)));
        assert_eq!(App::take_composer_selection_change(&host), Some((0, 3)));
        assert_eq!(App::take_composer_selection_change(&host), None);
    }

    #[test]
    fn a_native_reopen_is_distinct_from_quit_and_hide() {
        let (_root, mut app, _events) = app();
        let host = Host::new(&app.waker, |_| {});
        host.attach(&mut app);
        app.actions.push(Action::SetCustomTitlebar(true));

        let output = app.host_frame(&host, input());
        if cfg!(any(target_os = "linux", windows)) {
            assert!(output.commands.contains(&WindowCommand::Close));
            assert_eq!(app.closed(), Closed::Reopen);
        } else {
            assert!(!output.commands.contains(&WindowCommand::Close));
        }
    }

    #[test]
    fn a_close_action_can_keep_the_app_in_the_tray() {
        let (_root, mut app, _events) = app();
        let host = Host::new(&app.waker, |_| {});
        host.attach(&mut app);
        app.test_tray_shown = Some(true);
        app.settings.keep_running_in_background = true;
        app.actions.push(Action::CloseWindow);

        assert!(
            app.host_frame(&host, input())
                .commands
                .contains(&WindowCommand::Close)
        );
        assert_eq!(app.closed(), Closed::Hide);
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
        assert_eq!(app.host_frame(&ctx, input()).copied, None);
        app.actions.push(Action::Quit);
        let output = app.host_frame(&ctx, input());
        assert!(output.commands.contains(&WindowCommand::Close));
        assert!(app.quit_requested);
    }
}
