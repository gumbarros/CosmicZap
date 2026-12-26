pub(super) use super::fixture::worker;
use super::*;
use crate::model::{Content, Delivery, Message};

mod archive_chats;
mod avatars;
mod backfills;
mod broadcast_lists;
mod chats;
mod connection;
mod disappearing;
mod downloads;
mod editing;
mod forwarding;
mod group_admin;
mod groups;
mod history;
mod ingest;
mod presence;
mod reactions;
mod read_state;
mod receipts;
mod replies;

const ME: &str = "15550001111@s.whatsapp.net";

pub(super) const PEER: &str = "4917663430455@s.whatsapp.net";

const PEER_LID: &str = "167650256810092@lid";

pub(super) fn own_message(id: &str, timestamp: i64) -> Message {
    Message {
        id: id.into(),
        chat: PEER.into(),
        sender: ME.into(),
        sender_name: None,
        from_me: true,
        timestamp,
        content: Content::text("hi"),
        status: Delivery::Sent,
        delivered_at: None,
        read_at: None,
        quoted: None,
        reactions: Vec::new(),
        history_order: None,
        edited: false,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: None,
    }
}

fn receipt(chat: &str, ids: &[&str], kind: ReceiptType) -> wa_events::Receipt {
    let chat: Jid = chat.parse().expect("jid");
    wa_events::Receipt::builder()
        .message_ids(ids.iter().map(|id| (*id).into()).collect())
        .source(MessageSource {
            chat: chat.clone(),
            sender: chat,
            ..Default::default()
        })
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .r#type(kind)
        .offline(false)
        .build()
}

fn sent_elsewhere(chat: &str, id: &str, timestamp: i64) -> (Arc<wa::Message>, MessageInfo) {
    let chat: Jid = chat.parse().unwrap();
    let info = MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: chat.clone(),
            sender: ME.parse().unwrap(),
            is_from_me: true,
            is_group: chat.is_group(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(timestamp).unwrap(),
        ..Default::default()
    };
    let message = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("sent from the phone".into());
        proto
    };
    (Arc::new(message), info)
}

fn history_entry(
    chat: &str,
    id: &str,
    from_me: bool,
    participant: Option<&str>,
    message: wa::Message,
    reactions: Vec<wa::Reaction>,
    secret: Option<Vec<u8>>,
) -> wa::HistorySyncMsg {
    {
        let mut proto = wa::HistorySyncMsg::default();
        proto.message = MessageField::some({
            let mut proto = wa::WebMessageInfo::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(chat.into());
                proto.from_me = Some(from_me);
                proto.id = Some(id.into());
                proto.participant = participant.map(str::to_owned);
                proto
            });
            proto.message = MessageField::some(message);
            proto.message_timestamp = Some(100);
            proto.reactions = reactions;
            proto.message_secret = secret;
            proto
        });
        proto
    }
}

fn file_history_entries(worker: &mut Worker, messages: Vec<wa::HistorySyncMsg>) {
    file_history_entries_for(worker, PEER, messages);
}

fn file_history_entries_for(worker: &mut Worker, chat: &str, messages: Vec<wa::HistorySyncMsg>) {
    worker.apply_history(
        ParsedHistory {
            chats: vec![parse_conversation({
                let mut proto = wa::Conversation::default();
                proto.id = chat.into();
                proto.messages = messages;
                proto
            })],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        false,
    );
}

fn incoming(id: &str, timestamp: i64) -> Message {
    Message {
        from_me: false,
        sender: PEER.into(),
        status: Delivery::None,
        ..own_message(id, timestamp)
    }
}

fn history(unread: u32) -> ParsedHistory {
    ParsedHistory {
        chats: vec![parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.unread_count = Some(unread);
            proto.conversation_timestamp = Some(200);
            proto
        })],
        push_names: Vec::new(),
        lids: Vec::new(),
        stickers: Vec::new(),
    }
}

/// Enumerates synthetic send commands and matching unsent payloads with a shared quote target.
pub(super) fn reply_sends(quoting: Option<crate::model::ReplyTarget>) -> Vec<(Command, Unsent)> {
    let gif = Gif {
        id: "fixture-gif".into(),
        still: None,
        animated: None,
        animated_source: None,
        mp4: "https://example.invalid/fixture.mp4".into(),
        width: 2,
        height: 2,
    };
    vec![
        (
            Command::SendText {
                chat: PEER.into(),
                text: "Reply fixture".into(),
                quoting: quoting.clone(),
                mentions: Vec::new(),
                preview: None,
            },
            Unsent::Text("Reply fixture".into()),
        ),
        (
            Command::SendVoice {
                chat: PEER.into(),
                samples: vec![0.25; 8],
                quoting: quoting.clone(),
            },
            Unsent::Voice(vec![0.25; 8]),
        ),
        (
            Command::SendFiles {
                chat: PEER.into(),
                paths: vec!["/fixture/a.pdf".into(), "/fixture/b.png".into()],
                documents: false,
                view_once: false,
                caption: Some("Caption fixture".into()),
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Files {
                paths: vec!["/fixture/a.pdf".into(), "/fixture/b.png".into()],
                documents: false,
                view_once: false,
                caption: Some("Caption fixture".into()),
            },
        ),
        (
            Command::SendFiles {
                chat: PEER.into(),
                paths: vec!["/fixture/c.png".into()],
                documents: true,
                view_once: false,
                caption: None,
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Files {
                paths: vec!["/fixture/c.png".into()],
                documents: true,
                view_once: false,
                caption: None,
            },
        ),
        (
            Command::SendImage {
                chat: PEER.into(),
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 4],
                view_once: false,
                caption: Some("Picture fixture".into()),
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Image {
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 4],
                view_once: false,
                caption: Some("Picture fixture".into()),
            },
        ),
        (
            Command::SendSticker {
                chat: PEER.into(),
                path: "/fixture/sticker.webp".into(),
                quoting: quoting.clone(),
            },
            Unsent::Sticker,
        ),
        (
            Command::StickerMade {
                result: Ok("/fixture/made-sticker.webp".into()),
                chat: Some(PEER.into()),
                quoting: quoting.clone(),
            },
            Unsent::Sticker,
        ),
        (
            Command::SendGif {
                chat: PEER.into(),
                gif,
                quoting,
            },
            Unsent::Gif,
        ),
    ]
}

/// A reaction from `sender` in the direct chat with [`PEER`], sent at
/// `sent_at` milliseconds; an empty emoji removes it.
fn react_to(worker: &mut Worker, target: &str, sender: &str, emoji: &str, sent_at: i64) {
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some(target.into());
                proto
            });
            proto.text = Some(emoji.into());
            proto.sender_timestamp_ms = Some(sent_at);
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_from_me: sender == ME,
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(sent_at / 1000).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
}

fn reactions(worker: &Worker, id: &str) -> Vec<(String, String)> {
    worker
        .archive
        .message(PEER, id)
        .unwrap()
        .expect("message")
        .reactions
        .into_iter()
        .map(|reaction| (reaction.sender, reaction.emoji))
        .collect()
}
