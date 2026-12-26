
use super::*;

fn poll() -> wa::message::PollCreationMessage {
    let mut poll = wa::message::PollCreationMessage::default();
    poll.name = Some("Where?".into());
    poll.options = vec![{
        let mut option = wa::message::poll_creation_message::Option::default();
        option.option_name = Some("Here".into());
        option
    }];
    poll.selectable_options_count = Some(1);
    poll.hide_participant_name = Some(true);
    poll.end_time = Some(1_800_000_000_000);
    poll
}

#[test]
fn classifies_hidden_voter_name_poll_sent_as_v6() {
    let mut message = wa::Message::default();
    message.poll_creation_message_v6 = MessageField::some(poll());
    assert!(matches!(
        classify(&message),
        Some(Content::Poll { question, options, state, .. })
            if question == "Where?" && options == ["Here"] && state.hide_voter_names
    ));
    assert!(polls::definition(message.base_message()).is_some());
}

#[test]
fn classifies_quiz_poll_sent_as_v5() {
    let mut message = wa::Message::default();
    message.poll_creation_message_v5 = MessageField::some(poll());
    assert!(matches!(classify(&message), Some(Content::Poll { .. })));
}
