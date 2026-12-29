//! The desktop's light or dark preference on Linux.
//!
//! winit reports no system theme on X11 and none on most Wayland desktops,
//! so "Follow system" always stayed dark (#483). The desktop portal publishes
//! the preference as `org.freedesktop.appearance color-scheme` on GNOME, KDE
//! and inside Flatpak. A thread of its own reads it and follows its change
//! signal, waking the window only when the answer changes, so a slow or
//! absent session bus never holds up the window and nothing polls.
//! Spotifast reads it the same way.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use zbus::{OwnedVariant, Variant};

const UNKNOWN: u8 = 0;
const DARK: u8 = 1;
const LIGHT: u8 = 2;

const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

/// The latest preference the portal reported.
pub struct SystemAppearance {
    scheme: Arc<AtomicU8>,
}

impl SystemAppearance {
    /// Starts following the portal; `wake` runs whenever the answer changes.
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let scheme = Arc::new(AtomicU8::new(UNKNOWN));
        let shared = scheme.clone();
        let spawned = std::thread::Builder::new()
            .name("cosmiczap-appearance".to_owned())
            .spawn(move || {
                if let Err(error) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(zbus::Error::from)
                    .and_then(|rt| rt.block_on(watch(&shared, &wake)))
                {
                    log::debug!("the desktop's colour scheme is unavailable: {error}");
                }
            });
        if let Err(error) = spawned {
            log::warn!("unable to watch the desktop's colour scheme: {error}");
        }
        Self { scheme }
    }

    /// A desktop that always prefers `dark`, for tests elsewhere.
    #[cfg(test)]
    pub fn fixed(dark: bool) -> Self {
        Self {
            scheme: Arc::new(AtomicU8::new(if dark { DARK } else { LIGHT })),
        }
    }

    /// Whether the desktop prefers dark, once the portal has answered.
    pub fn dark(&self) -> Option<bool> {
        match self.scheme.load(Ordering::Relaxed) {
            DARK => Some(true),
            LIGHT => Some(false),
            _ => None,
        }
    }
}

async fn watch(scheme: &AtomicU8, wake: &dyn Fn()) -> zbus::Result<()> {
    use futures_util::StreamExt;
    let connection = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    // Subscribe before reading, so a change in between is not missed.
    let mut changes = proxy
        .receive_signal_with_args("SettingChanged", &[(0, NAMESPACE)])
        .await?;
    // `ReadOne` arrived in version 2 of the interface; `Read` wraps the
    // same answer in one more variant.
    let current: zbus::Result<OwnedVariant> = match proxy.call("ReadOne", &(NAMESPACE, KEY)).await {
        Ok(value) => Ok(value),
        Err(_) => proxy.call("Read", &(NAMESPACE, KEY)).await,
    };
    if let Some(value) = current.ok().as_deref().and_then(color_scheme) {
        publish(scheme, value, wake);
    }
    while let Some(message) = changes.next().await {
        let Ok((namespace, key, value)) = message
            .body()
            .deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if namespace == NAMESPACE
            && key == KEY
            && let Some(value) = color_scheme(&value)
        {
            publish(scheme, value, wake);
        }
    }
    Ok(())
}

fn publish(scheme: &AtomicU8, value: u32, wake: &dyn Fn()) {
    let next = stored(value);
    if scheme.swap(next, Ordering::Relaxed) != next {
        wake();
    }
}

/// The portal's value: 1 prefers dark, 2 prefers light, 0 states no
/// preference, which desktops draw light.
fn stored(value: u32) -> u8 {
    if value == 1 { DARK } else { LIGHT }
}

/// Unwraps the number from the one or two variants it arrives in.
fn color_scheme(value: &Variant<'_>) -> Option<u32> {
    match value {
        Variant::U32(value) => Some(*value),
        Variant::Variant(inner) => color_scheme(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portals_answer_is_read_through_either_wrapping() {
        assert_eq!(color_scheme(&Variant::U32(1)), Some(1));
        assert_eq!(
            color_scheme(&Variant::Variant(Box::new(Variant::U32(2)))),
            Some(2)
        );
        assert_eq!(color_scheme(&Variant::Str("dark".into())), None);
    }

    #[test]
    fn no_preference_is_drawn_light() {
        assert_eq!(stored(1), DARK);
        assert_eq!(stored(2), LIGHT);
        assert_eq!(stored(0), LIGHT);
    }

    #[test]
    fn a_change_wakes_the_window_once() {
        let scheme = AtomicU8::new(UNKNOWN);
        let woken = std::cell::Cell::new(0);
        let wake = || woken.set(woken.get() + 1);
        publish(&scheme, 1, &wake);
        publish(&scheme, 1, &wake);
        publish(&scheme, 2, &wake);
        assert_eq!(woken.get(), 2);
        let appearance = SystemAppearance {
            scheme: Arc::new(AtomicU8::new(scheme.load(Ordering::Relaxed))),
        };
        assert_eq!(appearance.dark(), Some(false));
    }

    /// Reads the running desktop's portal. Needs a session bus with
    /// xdg-desktop-portal, so it only runs when asked for.
    #[test]
    #[ignore]
    fn the_desktop_portal_answers() {
        let appearance = SystemAppearance::spawn(|| {});
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while appearance.dark().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            appearance.dark().is_some(),
            "the portal gave no colour scheme"
        );
    }
}
