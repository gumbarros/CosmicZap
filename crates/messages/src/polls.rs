//! Finds the poll in a message.

use super::*;

/// Every top-level field that carries a `PollCreationMessage`.
///
/// WhatsApp moves a poll into a newer slot when it uses an extended setting:
/// `poll_type` quizzes use V5, and end time, hidden voter names and added
/// options use V6. Checking only the older slots makes those polls look
/// unsupported. The pinned whatsapp-rust treats all of them as polls too.
pub fn definition(message: &wa::Message) -> Option<&wa::message::PollCreationMessage> {
    message
        .poll_creation_message
        .as_option()
        .or(message.poll_creation_message_v2.as_option())
        .or(message.poll_creation_message_v3.as_option())
        .or(message.poll_creation_message_v5.as_option())
        .or(message.poll_creation_message_v6.as_option())
}
