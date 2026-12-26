//! Reads private group invitations.

use super::*;

use wa::message::GroupInviteMessage;

pub fn join_fields(invite: &GroupInviteMessage) -> Option<(Jid, &str, i64)> {
    let group = invite.group_jid.as_deref()?.parse::<Jid>().ok()?;
    let code = invite.invite_code.as_deref()?;
    let expiration = invite.invite_expiration?;
    (group.is_group() && !group.user.is_empty() && !code.trim().is_empty() && expiration > 0)
        .then_some((group, code, expiration))
}

pub(crate) fn content(invite: &GroupInviteMessage) -> Content {
    Content::GroupInvitation {
        name: non_empty(&invite.group_name),
        caption: non_empty(&invite.caption),
        expires: invite.invite_expiration.filter(|date| *date > 0),
        missing_join_fields: join_fields(invite).is_none(),
    }
}
