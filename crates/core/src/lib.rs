//! Application state, and the one crate the interface uses for everything
//! below it.

pub mod a11y;
pub mod account;
pub mod announcer;
pub mod app;
pub mod app_lock;
pub mod appearance;
pub mod autostart;
pub mod bounded_image;
#[cfg(any(test, feature = "demo"))]
pub mod demo;
pub mod diagnostics;
pub mod image_preview;
pub mod media_pause;
pub mod notify;
pub mod single_instance;
pub mod ui;

// The interface depends on this crate alone and reaches the others through it.
pub use cosmiczap_archive::{archive, paths, sounds};
pub use cosmiczap_backend::{backend, wallpaper};
pub use cosmiczap_calls::{call_audio, calls, video_rate};
pub use cosmiczap_engine::{call_diag, identity, list_nav, speed, timestretch, voice, waker};
pub use cosmiczap_i18n::{bidi, i18n};
pub use cosmiczap_media::{animation, audio, call_tones, camera, lottie, video};
pub use cosmiczap_model::{
    backdrop, blocking, devices, emoji, geo, group_admin, markup, mentions, model, nav, new_group,
    opener, privacy, safety, settings, sticker_meta, sticker_search, target, theme, transcript,
    util,
};
pub use cosmiczap_net::{proxy, tls, transport, updates};

/// Pixel formats shared by the existing media decoders and palette.
pub use theme::Color32;

pub use image::RgbaImage;
