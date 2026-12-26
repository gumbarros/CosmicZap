//! CosmicZap backend: the WhatsApp protocol worker.

pub mod backend;
pub mod wallpaper;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::settings` wherever the module is.
use cosmiczap_archive::{archive, paths, sounds};
use cosmiczap_calls::calls;
use cosmiczap_engine::voice;
use cosmiczap_i18n::i18n;
use cosmiczap_media::animation;
use cosmiczap_messages as messages;
#[cfg(test)]
use cosmiczap_model::markup;
use cosmiczap_model::{
    blocking, group_admin, mentions, model, new_group, opener, privacy, safety, settings,
    sticker_meta, theme, util,
};
use cosmiczap_net::{proxy, tls, transport, updates};
