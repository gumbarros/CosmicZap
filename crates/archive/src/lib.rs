//! CosmicZap storage: the encrypted archive, application folders and sounds.

pub mod archive;
pub mod paths;
pub mod sounds;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::settings` wherever the module is.
use cosmiczap_engine::{identity, speed};
use cosmiczap_model::{mentions, model, settings, util};
