//! CosmicZap message reading: WhatsApp's protobufs and history chunks turned into
//! application types, and the names their media files are saved under.
//!
//! Nothing here holds state or knows the worker, the archive, or the network,
//! so a change to those does not rebuild it.

mod bot_replies;
pub mod calls;
pub mod group_invites;
pub mod history;
pub mod interactive;
pub mod live_location;
pub mod media_paths;
pub mod parse;
pub mod polls;

use std::path::{Path, PathBuf};

use live_location::*;
use parse::*;
use whatsapp_rust::features::message_edit::{
    SecretEncKind, extract_envelope, extract_secret_encrypted,
};
use whatsapp_rust::prelude::{Jid, MessageExt, MessageField, wa};
use whatsapp_rust::types::message::MessageSource;
use whatsapp_rust::wacore::history_sync::{HistorySyncStream, MAX_DECOMPRESSED};
use whatsapp_rust::wacore_binary::jid::JidExt;
use whatsapp_rust::waproto::protobuf::Message as _;

// The modules below live in lower crates and are named here so that code in
// this one can say `crate::model` wherever the module is.
use cosmiczap_model::{mentions, model, safety};

use crate::model::{
    ChatKind, Content, Delivery, InteractiveAction, InteractiveButton, InteractiveCard,
    InteractiveOption, LinkPreview, Media, Message, Pinner, Quoted,
};
