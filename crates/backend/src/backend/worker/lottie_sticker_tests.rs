
use super::*;

#[test]
fn recognizes_nested_lottie_sticker_and_keeps_its_media_type() {
    let mut sticker = wa::message::StickerMessage::default();
    sticker.mimetype = Some("application/was".to_owned());
    sticker.is_lottie = Some(true);
    sticker.is_animated = Some(true);
    let mut nested = wa::Message::default();
    nested.sticker_message = MessageField::some(sticker);
    let mut wrapper = wa::message::FutureProofMessage::default();
    wrapper.message = MessageField::some(nested);
    let mut message = wa::Message::default();
    message.lottie_sticker_message = MessageField::some(wrapper);
    let content = classify(&message).expect("recognized Lottie");
    assert!(matches!(
        content,
        Content::Sticker { media, animated: true, .. } if media.mime == "application/was"
    ));
    assert!(sticker_of(message.base_message()).is_some());
}

#[test]
fn recognizes_audio_sticker_and_its_sound() {
    let mut audio = wa::message::AudioMessage::default();
    audio.mimetype = Some("audio/ogg; codecs=opus".to_owned());
    let mut sticker = wa::message::StickerMessage::default();
    sticker.mimetype = Some("image/webp".to_owned());
    sticker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
        audio,
    )));
    let mut nested = wa::Message::default();
    nested.sticker_message = MessageField::some(sticker);
    let mut wrapper = wa::message::FutureProofMessage::default();
    wrapper.message = MessageField::some(nested);
    let mut message = wa::Message::default();
    message.audio_sticker_message = MessageField::some(wrapper);
    assert!(matches!(
        classify(&message),
        Some(Content::Sticker { media, audio: Some(_), .. }) if media.mime == "image/webp"
    ));
    let sound = sticker_audio_of(message.base_message()).expect("sound");
    assert_eq!(sound.mimetype.as_deref(), Some("audio/ogg; codecs=opus"));
}

#[test]
fn still_recognizes_regular_webp_stickers() {
    let mut sticker = wa::message::StickerMessage::default();
    sticker.mimetype = Some("image/webp".to_owned());
    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(sticker);
    assert!(matches!(
        classify(&message),
        Some(Content::Sticker { media, animated: false, .. }) if media.mime == "image/webp"
    ));
}
