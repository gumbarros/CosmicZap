//! CosmicZap media: audio, video, animations and the camera.

pub mod animation;
pub mod audio;
pub mod call_tones;
pub mod camera;
pub mod lottie;
pub mod video;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::settings` wherever the module is.
use cosmiczap_engine::{identity, speed, timestretch, voice, waker};
