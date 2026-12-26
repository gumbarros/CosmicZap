//! CosmicZap calls: the call state machine, call audio and video rate control.

pub mod call_audio;
pub mod calls;
pub mod video_rate;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::settings` wherever the module is.
use cosmiczap_engine::call_diag;
use cosmiczap_media::{audio, camera, video};
use cosmiczap_model::{devices, model, settings, util};
