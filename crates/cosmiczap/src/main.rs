//! CosmicZap: a native WhatsApp client for the COSMIC desktop.
//!
//! The core (accounts, chats, calls, the encrypted archive) is the `cosmiczap`
//! crate. This crate is its libcosmic interface.

mod keys;
mod list;
mod look;
mod menu;
mod model;
mod shell;
#[cfg(feature = "demo")]
mod shot;
mod views;

use anyhow::{Context as _, Result};
use clap::Parser;
use cosmic::iced::{Size, window};
use cosmiczap_core::model::Action;
use cosmiczap_core::{app, backend, paths, settings, single_instance};

pub const NAME: &str = "CosmicZap";
pub use cosmiczap_core::identity::APP_ID;
/// Below this window width the chat list and the open chat take turns.
pub const NARROW: f32 = 720.0;

/// A native WhatsApp client for the COSMIC desktop.
#[derive(Debug, Parser)]
#[command(name = "cosmiczap", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Control>,
    /// Log more from the WhatsApp library.
    #[arg(short, long)]
    verbose: bool,
    /// Start in the tray without opening a window, when the tray is available.
    #[arg(long)]
    start_hidden: bool,
    /// Start with offline sample chats.
    #[cfg(feature = "demo")]
    #[arg(long)]
    demo: bool,
    /// Demo view, such as `chat`, `settings`, `login`, or a comma-separated mix.
    #[cfg(feature = "demo")]
    #[arg(long, requires = "demo")]
    demo_page: Option<String>,
    /// Save the demo window as a PNG and quit.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "PATH", requires = "demo")]
    demo_shot: Option<std::path::PathBuf>,
    /// Delay before the screenshot, in milliseconds.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "MS", default_value_t = 2500)]
    demo_shot_delay: u64,
    /// Demo window size as WxH.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "WxH")]
    demo_size: Option<String>,
    /// A number, a `wa.me` link, or a `whatsapp://` URI naming the chat to open.
    #[arg(value_name = "TARGET")]
    target: Option<String>,
}

#[derive(Debug, clap::Subcommand)]
enum Control {
    /// Reload palettes in the running copy without showing its window.
    ReloadThemes,
    /// Quit the running copy, which closing its window leaves in the tray.
    Quit,
}

impl Control {
    fn verb(&self) -> &'static str {
        match self {
            Control::ReloadThemes => "reload-themes",
            Control::Quit => "quit",
        }
    }
}

/// The interface's text in the person's language. The catalogs come from
/// ZapFast and name it; this application says its own name.
pub fn tr(locale: cosmiczap_core::i18n::Locale, text: &'static str) -> String {
    cosmiczap_core::i18n::gettext(locale, text).replace("ZapFast", NAME)
}

pub fn open_url(url: &str) {
    if let Err(error) = cosmiczap_core::opener::open_web(url) {
        log::warn!("could not open a link: {error}");
    }
}

pub fn window_settings(settings: &settings::Settings) -> window::Settings {
    let geometry = settings.window_geometry();
    let size = geometry
        .size
        .map_or(Size::new(1100.0, 760.0), |[width, height]| {
            Size::new(width, height)
        });
    // The desktop knows a window by this: without it, one opened again is not
    // the application pinned to the dock.
    let platform_specific = window::settings::PlatformSpecific {
        application_id: APP_ID.to_owned(),
        ..Default::default()
    };
    window::Settings {
        size,
        platform_specific,
        // Asked for later, the blur misses the first frame.
        blur: cosmic::theme::active().transparent,
        min_size: Some(Size::new(360.0, 420.0)),
        maximized: settings.window_maximized,
        decorations: false,
        // As libcosmic makes the first window. The frosted theme draws
        // see-through pixels, and a compositor does not repaint what is
        // behind a window that claims to be opaque, so the glass flickers.
        transparent: true,
        exit_on_close_request: false,
        ..Default::default()
    }
}

/// Runs a control command against the running copy and exits.
fn control(command: &Control, dirs: &paths::AppDirs) -> Result<()> {
    use single_instance::Sent;
    match (
        command,
        single_instance::send(&dirs.runtime, command.verb()),
    ) {
        (_, Sent::Taken) | (Control::Quit, Sent::NotRunning) => Ok(()),
        (_, Sent::NotRunning) => anyhow::bail!("{NAME} is not running"),
        (_, Sent::Older) => anyhow::bail!("The running {NAME} is too old for this command"),
        (_, Sent::Failed(error)) => anyhow::bail!("Could not reach the running {NAME}: {error}"),
    }
}

struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let discovered = paths::AppDirs::discover();
    if let Some(command) = &cli.command {
        return control(command, &discovered);
    }
    let target = cli
        .target
        .as_deref()
        .and_then(cosmiczap_core::target::parse);
    let invite = cli
        .target
        .as_deref()
        .and_then(cosmiczap_core::safety::group_invite_code);
    if let Some(argument) = &cli.target {
        anyhow::ensure!(
            target.is_some() || invite.is_some(),
            "{NAME} cannot read a phone number or group invite link from {argument}"
        );
    }
    let waker = backend::Waker::default();
    #[cfg(feature = "demo")]
    let demo = cli.demo;
    #[cfg(not(feature = "demo"))]
    let demo = false;
    let instance = if demo {
        None
    } else {
        // A hidden start must not surface a copy that is already running.
        let verb = match (&target, &invite) {
            (Some(request), _) => request.verb(),
            (None, Some(code)) => format!("invite {code}"),
            (None, None) if cli.start_hidden => "ping".to_owned(),
            (None, None) => "show".to_owned(),
        };
        match single_instance::acquire(&discovered.runtime, &waker, &verb) {
            single_instance::Outcome::Only(guard) => Some(guard),
            single_instance::Outcome::Unanswered => {
                anyhow::bail!("{NAME} is already running but did not answer")
            }
            _ => {
                eprintln!("{NAME} is already running");
                return Ok(());
            }
        }
    };
    let demo_root = demo.then(|| {
        std::env::temp_dir().join(format!(
            "cosmiczap-demo-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_millisecond(),
        ))
    });
    let dirs = match &demo_root {
        Some(root) => paths::AppDirs::under(root),
        None => discovered,
    };
    let _demo_root = demo_root.map(RemoveOnDrop);
    dirs.ensure()
        .context("could not create the application's folders")?;
    // `cosmiczap` is a prefix: it covers every crate of the workspace.
    let filter = if cli.verbose {
        "info,cosmiczap=debug,whatsapp_rust=debug,wacore=debug"
    } else {
        "warn,cosmiczap=info,Client=info,arboard=error"
    };
    cosmiczap_core::diagnostics::start_logging(&dirs, filter, env!("CARGO_PKG_VERSION"), demo)
        .context("could not start logging")?;
    if !demo {
        dirs.adopt_single_account()
            .context("could not move the linked account into its folder")?;
    }
    cosmiczap_core::audio::name_application(NAME);
    let (mut settings, loaded) = settings::Settings::load_checked(&dirs.settings_file());
    if !demo
        && loaded
        && cosmiczap_core::sounds::tidy(&mut settings, &dirs.state)
        && let Err(error) = settings.save(&dirs.settings_file())
    {
        log::warn!("could not save the notification sounds' copies: {error}");
    }
    cosmiczap_core::util::prepare_phone_formats();

    #[allow(unused_mut)]
    let mut window = window_settings(&settings);
    look::prefer_colour_emoji();
    let mut app = make_app(demo, &waker, dirs, settings)?;
    if let Some(guard) = &instance {
        app.set_remote_control(guard);
    }
    if let Some(request) = &target {
        app.actions
            .push(Action::IntendChatHistory(request.chat.clone()));
        app.actions.push(Action::StartChat {
            name: request.display_name(),
            id: request.chat.clone(),
            dismiss_dialog: true,
        });
        if let Some(text) = &request.text {
            app.actions.push(Action::PrefillComposer {
                chat: request.chat.clone(),
                text: text.clone(),
            });
        }
    }
    if let Some(code) = &invite {
        app.actions
            .push(Action::OpenUrl(format!("https://chat.whatsapp.com/{code}")));
    }
    #[cfg(feature = "demo")]
    if demo {
        cosmiczap_core::demo::populate(&mut app);
        cosmiczap_core::demo::apply_flags(&mut app, cli.demo_page.as_deref());
        if let Some((width, height)) = cli
            .demo_size
            .as_deref()
            .and_then(|size| size.split_once('x'))
        {
            window.size = Size::new(width.parse()?, height.parse()?);
        }
    }
    let start_hidden = cli.start_hidden
        && !demo
        && target.is_none()
        && invite.is_none()
        && app.host_start_hidden();
    let options = cosmic::app::Settings::default()
        .size(window.size)
        .exit_on_close(false)
        .is_daemon(true)
        .no_main_window(start_hidden);
    cosmic::app::run::<shell::Shell>(
        options,
        shell::Flags {
            app,
            waker,
            start_hidden,
            initial_size: window.size,
            #[cfg(feature = "demo")]
            shot: cli
                .demo_shot
                .map(|path| (path, std::time::Duration::from_millis(cli.demo_shot_delay))),
        },
    )
    .context("could not open the window")?;
    drop(instance);
    Ok(())
}

fn make_app(
    demo: bool,
    waker: &backend::Waker,
    dirs: paths::AppDirs,
    settings: settings::Settings,
) -> Result<app::App> {
    #[cfg(feature = "demo")]
    if demo {
        return Ok(app::App::demo(waker, dirs, settings));
    }
    let _ = demo;
    app::App::new(waker, dirs, settings, app::AppOptions { tray: true })
        .context("could not start the application")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_opened_again_is_see_through_like_the_first() {
        assert!(window_settings(&settings::Settings::default()).transparent);
    }

    #[test]
    fn a_window_opened_again_is_still_the_pinned_application() {
        let window = window_settings(&settings::Settings::default());
        assert_eq!(window.platform_specific.application_id, APP_ID);
    }
}
