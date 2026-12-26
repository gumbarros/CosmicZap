//! Mentions and quotes in messages.

use super::*;

impl Worker {
    /// Returns raw mention tokens and canonical ids.
    pub(super) fn mentions_of(&self, raw: &[String]) -> Vec<MentionRef> {
        raw.iter()
            .filter_map(|jid| {
                if jid == crate::mentions::ALL_ID {
                    return Some(crate::mentions::everyone_ref());
                }
                let user = jid.split('@').next()?.to_owned();
                if user.is_empty() {
                    return None;
                }
                Some(MentionRef {
                    user,
                    id: self.canonical_str(jid),
                })
            })
            .collect()
    }

    /// Whether this chat may mention everyone and `text` carries `@all`.
    pub(super) fn wants_mention_all(&self, chat: &str, text: &str) -> bool {
        crate::mentions::has_everyone_token(text)
            && self
                .archive
                .chat(chat)
                .ok()
                .flatten()
                .is_some_and(|chat| chat.can_mention_everyone())
    }

    /// Parses a protocol quote, preserving its source chat separately from the containing conversation.
    pub(super) fn quoted_of(&self, base: &wa::Message) -> Option<Quoted> {
        let context = context_of(base)?;
        let id = context.stanza_id.clone().filter(|id| !id.is_empty())?;
        let sender = context
            .participant
            .as_deref()
            .map(|participant| self.canonical_str(participant))
            .unwrap_or_default();
        let (summary, labelled, listed) = context
            .quoted_message
            .as_option()
            .map(|quoted| {
                let base = quoted.base_message();
                let content = classify(quoted);
                (
                    content.as_ref().map(Content::summary).unwrap_or_default(),
                    content.as_ref().map(Content::labelled),
                    self.mentions_of(&recorded_mention_ids(base)),
                )
            })
            .unwrap_or_default();
        let summary = self.pn_tokens(&summary);
        let mentions = self.quote_mentions(&summary, listed);
        Some(Quoted {
            labelled,
            chat: context
                .remote_jid
                .as_deref()
                .map(|chat| self.canonical_str(chat)),
            sender_name: self.name_for(&sender),
            id,
            sender,
            summary,
            mentions,
        })
    }

    /// Matches a quote's mentions to its summary, whose privacy-id tokens
    /// `pn_tokens` turned into phone numbers: a mention listed under its
    /// privacy id would otherwise no longer find its token, and the quote
    /// would show the bare number. Without metadata (WhatsApp often strips
    /// the quoted message's context), mentions come from the `@user` tokens.
    pub(super) fn quote_mentions(&self, summary: &str, listed: Vec<MentionRef>) -> Vec<MentionRef> {
        if listed.is_empty() {
            return self.mention_tokens(summary);
        }
        listed
            .into_iter()
            .map(|mention| MentionRef {
                user: self
                    .lid_to_pn
                    .get(&mention.user)
                    .cloned()
                    .unwrap_or(mention.user),
                id: self.canonical_str(&mention.id),
            })
            .collect()
    }

    /// Replaces known privacy ids in `@user` tokens with phone-number ids.
    pub(super) fn pn_tokens(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('@') {
            out.push_str(&rest[..at]);
            out.push('@');
            let after = &rest[at + 1..];
            let digits = after
                .char_indices()
                .find(|(_, c)| !c.is_ascii_digit())
                .map_or(after.len(), |(index, _)| index);
            match self.lid_to_pn.get(&after[..digits]) {
                Some(pn) if digits > 0 => {
                    out.push_str(pn);
                    rest = &after[digits..];
                }
                _ => rest = after,
            }
        }
        out.push_str(rest);
        out
    }

    /// Infers canonical mention ids from `@user` tokens.
    pub(super) fn mention_tokens(&self, text: &str) -> Vec<MentionRef> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find('@') {
            let after = &rest[at + 1..];
            let digits = after
                .char_indices()
                .find(|(_, c)| !c.is_ascii_digit())
                .map_or(after.len(), |(index, _)| index);
            let user = &after[..digits];
            if digits >= 5 {
                let id = match self.lid_to_pn.get(user) {
                    Some(pn) => format!("{pn}@s.whatsapp.net"),
                    None => format!("{user}@s.whatsapp.net"),
                };
                let id = self.canonical_str(&id);
                if !found.iter().any(|known: &MentionRef| known.user == user) {
                    found.push(MentionRef {
                        user: user.to_owned(),
                        id,
                    });
                }
            }
            rest = after;
        }
        found
    }

    /// Resolves the message a send replies to. A reply whose original cannot
    /// be quoted is refused rather than sent as an unrelated message: the
    /// quote needs the original's archived row and its raw protobuf. A
    /// view-once message has none, so its quote is built from the row.
    pub(super) fn quote_target(
        &self,
        chat: &str,
        target: Option<&crate::model::ReplyTarget>,
    ) -> Result<Option<(wa::ContextInfo, Quoted)>, Refusal> {
        let Some(target) = target else {
            return Ok(None);
        };
        let id = target.id.as_str();
        let source = target.source_chat(chat);
        let unavailable = Refusal::QuoteUnavailable;
        if id.is_empty() {
            return Err(unavailable);
        }
        let row = self
            .archive
            .message(source, id)
            .map_err(|_| unavailable)?
            .ok_or(unavailable)?;
        if matches!(row.content, Content::Revoked) {
            return Err(unavailable);
        }
        let raw = self.archive.raw(source, id).map_err(|_| unavailable)?;
        let original = match (raw, &row.content) {
            (Some(raw), _) => wa::Message::decode_from_slice(&raw).map_err(|_| unavailable)?,
            (
                None,
                Content::PhoneOnly {
                    view_once: true,
                    once,
                    ..
                },
            ) => quoted_view_once(*once),
            (None, _) => return Err(unavailable),
        };
        let jid = Self::jid_of(chat).ok_or(unavailable)?;
        let source_jid = Self::jid_of(source).ok_or(unavailable)?;
        let sender = Self::jid_of(&row.sender).ok_or(unavailable)?;
        if source != chat
            && (row.private_reply_recipient().is_none()
                || self.canonical_str(&row.sender) != self.canonical_str(chat))
        {
            return Err(unavailable);
        }
        let mut context = whatsapp_rust::wacore::proto_helpers::build_quote_context_with_info(
            row.id.clone(),
            &sender,
            &source_jid,
            &jid,
            &original,
        );
        // The quoted copy can still carry the everyone bit. Clear it so a
        // reply does not notify the group again. The quote row keeps the
        // mention for display from the archived message.
        silence_everyone(&mut context);
        let shown = Quoted {
            labelled: Some(row.content.labelled()),
            chat: (source != chat).then(|| source.to_owned()),
            mentions: row.mentions.clone(),
            id: row.id,
            sender_name: if row.from_me {
                Some("You".to_owned())
            } else {
                row.sender_name
                    .clone()
                    .or_else(|| self.name_for(&row.sender))
            },
            sender: row.sender,
            summary: row.content.summary(),
        };
        Ok(Some((context, shown)))
    }

    /// Resolves an explicit quote source rather than assuming it belongs to the destination chat.
    #[cfg(test)]
    pub(super) fn quote(
        &self,
        chat: &str,
        id: Option<&str>,
    ) -> Result<Option<(wa::ContextInfo, Quoted)>, Refusal> {
        self.quote_target(chat, id.map(crate::model::ReplyTarget::from).as_ref())
    }
}
