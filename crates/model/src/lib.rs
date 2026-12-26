//! CosmicZap data: application types, settings, themes and text rules.

pub mod backdrop;
pub mod blocking;
pub mod devices;
pub mod emoji;
pub mod geo;
pub mod group_admin;
pub mod markup;
pub mod mentions;
pub mod model;
pub mod nav;
pub mod new_group;
pub mod opener;
pub mod privacy;
pub mod safety;
pub mod settings;
pub mod sticker_meta;
pub mod sticker_search;
pub mod target;
pub mod theme;
pub mod transcript;
pub mod util;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::settings` wherever the module is.
use cosmiczap_i18n::i18n;
use cosmiczap_net::proxy;
