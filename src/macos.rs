//! Main-thread AppKit application menus. The menu outlives windows, just like
//! the link and tray; reopening replaces only its repaint callback. The
//! traffic lights are placed by fastframe-titlebar. The Messages theme's
//! translucent sidebar is AppKit's own sidebar material, behind the window.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use objc2_app_kit::{NSApplication, NSText};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Native, Submenu};

use crate::model::{Action, Dialog, Page};

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn item(id: &str, text: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::with_id(
        id,
        text,
        true,
        shortcut.map(|key| key.parse().expect("menu shortcut")),
    )
}

/// Makes the menu in the interface's language. It is made once, at start,
/// and outlives the window, so a language chosen later reaches it at the
/// next start. AppKit's own items, which it localizes itself, stay as they are.
fn build_menu(locale: crate::i18n::Locale) -> tray_icon::menu::Result<Menu> {
    use crate::i18n::{gettext, pgettext};
    let menu = Menu::new();
    let app = Submenu::new("CosmicZap", true);
    app.append_items(&[
        &item("about", gettext(locale, "About CosmicZap").as_ref(), None),
        &Native::separator(),
        &item(
            "settings",
            gettext(locale, "Settings…").as_ref(),
            Some("Super+Comma"),
        ),
        &Native::separator(),
        &Native::services(None),
        &Native::separator(),
        &Native::hide(Some(gettext(locale, "Hide CosmicZap").as_ref())),
        &Native::hide_others(None),
        &Native::show_all(None),
        &Native::separator(),
        &item(
            "quit",
            gettext(locale, "Quit CosmicZap").as_ref(),
            Some("Super+KeyQ"),
        ),
    ])?;
    let file = Submenu::new(gettext(locale, "File").as_ref(), true);
    file.append_items(&[
        &item(
            "new",
            gettext(locale, "New Chat…").as_ref(),
            Some("Super+KeyN"),
        ),
        &Native::separator(),
        &item(
            "close",
            gettext(locale, "Close Window").as_ref(),
            Some("Super+KeyW"),
        ),
    ])?;
    // "Edit" names the menu here, while the message menu uses the word as
    // its action: each has a message of its own, as "About" does (#352).
    let edit = Submenu::new(pgettext(locale, "application menu", "Edit").as_ref(), true);
    // Use the same shortcuts as the window's editor.
    edit.append_items(&[
        &item("undo", gettext(locale, "Undo").as_ref(), Some("Super+KeyZ")),
        &item(
            "redo",
            gettext(locale, "Redo").as_ref(),
            Some("Super+Shift+KeyZ"),
        ),
        &Native::separator(),
        &item("cut", gettext(locale, "Cut").as_ref(), Some("Super+KeyX")),
        &item("copy", gettext(locale, "Copy").as_ref(), Some("Super+KeyC")),
        &item(
            "paste",
            gettext(locale, "Paste").as_ref(),
            Some("Super+KeyV"),
        ),
        &item(
            "select-all",
            gettext(locale, "Select All").as_ref(),
            Some("Super+KeyA"),
        ),
        &Native::separator(),
        &item(
            "search",
            gettext(locale, "Find…").as_ref(),
            Some("Super+KeyF"),
        ),
    ])?;
    let view = Submenu::new(gettext(locale, "View").as_ref(), true);
    view.append_items(&[
        &item(
            "sidebar",
            gettext(locale, "Toggle Sidebar").as_ref(),
            Some("Super+KeyB"),
        ),
        &Native::separator(),
        &item(
            "zoom-in",
            gettext(locale, "Zoom In").as_ref(),
            Some("Super+Equal"),
        ),
        &item(
            "zoom-out",
            gettext(locale, "Zoom Out").as_ref(),
            Some("Super+Minus"),
        ),
        &item(
            "zoom-reset",
            gettext(locale, "Actual Size").as_ref(),
            Some("Super+Digit0"),
        ),
        &Native::separator(),
        &Native::fullscreen(None),
    ])?;
    let window = Submenu::new(gettext(locale, "Window").as_ref(), true);
    window.append_items(&[
        &Native::minimize(None),
        // The window's zoom, not the setting.
        &Native::maximize(Some(pgettext(locale, "application menu", "Zoom").as_ref())),
        &Native::separator(),
        &item(
            "show-window",
            gettext(locale, "Show CosmicZap").as_ref(),
            None,
        ),
    ])?;
    let help = Submenu::new(gettext(locale, "Help").as_ref(), true);
    help.append_items(&[
        &item(
            "shortcuts",
            gettext(locale, "Keyboard Shortcuts").as_ref(),
            Some("Super+Slash"),
        ),
        &item("help", gettext(locale, "CosmicZap Help").as_ref(), None),
    ])?;
    menu.append_items(&[&app, &file, &edit, &view, &window, &help])?;
    window.set_as_windows_menu_for_nsapp();
    help.set_as_help_menu_for_nsapp();
    Ok(menu)
}

pub fn attach_native(locale: crate::i18n::Locale, wake: impl Fn() + Send + Sync + 'static) {
    // Layout tests use headless contexts on test threads, without an NSApp.
    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        // The tray's menu shares muda's one handler; its ids are its own.
        if fastframe_tray::claim_menu_event(&event.id.0) {
            return;
        }
        if native_edit(&event.id.0) {
            return;
        }
        EVENTS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(event.id.0);
        wake();
    })));
    MENU.with_borrow_mut(|menu| {
        if menu.is_none() {
            match build_menu(locale) {
                Ok(created) => *menu = Some(created),
                Err(error) => log::warn!("could not create the application menu: {error}"),
            }
        }
        if let Some(menu) = menu {
            menu.init_for_nsapp();
        }
    });
}

/// A native file dialog runs a modal loop, so its text fields must receive
/// editing commands immediately.
fn native_edit(id: &str) -> bool {
    use objc2::sel;
    let selector = match id {
        "copy" => sel!(copy:),
        "cut" => sel!(cut:),
        "paste" => sel!(paste:),
        "undo" => sel!(undo:),
        "redo" => sel!(redo:),
        "select-all" => sel!(selectAll:),
        _ => return false,
    };
    let Some(main) = objc2::MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(main);
    let Some(responder) = app.keyWindow().and_then(|window| window.firstResponder()) else {
        return false;
    };
    // Only native text editors (including a file dialog's field editor) can
    // handle these selectors. GL views and AccessKit's dynamically subclassed
    // The application window uses the toolkit editor, regardless of its class name.
    if responder.downcast_ref::<NSText>().is_none() {
        return false;
    }
    // SAFETY: standard AppKit editing selectors; nil target walks the native
    // responder chain, and these actions accept a nil sender.
    unsafe { app.sendAction_to_from(selector, None, None) }
}

fn action(id: &str) -> Option<Action> {
    Some(match id {
        "about" => Action::ShowDialog(Dialog::About),
        "settings" => Action::Open(Page::Settings),
        "new" => Action::ShowDialog(Dialog::NewChat),
        "close" => Action::CloseWindow,
        "quit" => Action::Quit,
        "search" => Action::FocusSearch,
        "sidebar" => Action::ToggleSidebar,
        "zoom-in" => Action::ZoomBy(0.1),
        "zoom-out" => Action::ZoomBy(-0.1),
        "zoom-reset" => Action::ResetZoom,
        "shortcuts" => Action::ShowDialog(Dialog::Shortcuts),
        "help" => Action::OpenUrl("https://github.com/gumbarros/CosmicZap#readme".into()),
        "show-window" => Action::ShowWindow,
        _ => return None,
    })
}

pub fn drain(hidden: bool) -> Vec<Action> {
    let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|p| p.into_inner()));
    let mut actions = Vec::new();
    for id in events {
        if let Some(action) = action(&id) {
            if hidden
                && matches!(
                    action,
                    Action::ShowDialog(_) | Action::Open(_) | Action::FocusSearch
                )
            {
                actions.push(Action::ShowWindow);
            }
            actions.push(action);
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_uses_the_apps_close_quit_and_edit_paths() {
        assert!(matches!(action("close"), Some(Action::CloseWindow)));
        assert!(matches!(action("quit"), Some(Action::Quit)));
        assert!(matches!(action("show-window"), Some(Action::ShowWindow)));
        for shortcut in [
            "Super+KeyN",
            "Super+Comma",
            "Super+Equal",
            "Super+Digit0",
            "Super+Shift+KeyZ",
        ] {
            shortcut
                .parse::<tray_icon::menu::accelerator::Accelerator>()
                .unwrap();
        }
    }
}

thread_local! {
    /// The vibrancy behind the current window, while the theme asks for it,
    /// and whether it is drawn dark.
    static VIBRANCY: RefCell<Option<(objc2::rc::Retained<objc2_app_kit::NSVisualEffectView>, bool)>> =
        const { RefCell::new(None) };
}
