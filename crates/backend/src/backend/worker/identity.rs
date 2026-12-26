//! Who an id belongs to: privacy ids, phone numbers, and names.

use super::*;

/// The linked account's own ids and profile.
pub(super) struct OwnIdentity {
    pub(super) pn: Option<String>,
    pub(super) lid: Option<String>,
    pub(super) name: Option<String>,
    pub(super) about: Option<String>,
}

impl Worker {
    /// Keeps the profile changes WhatsApp accepted.
    pub(super) fn profile_saved(
        &mut self,
        name: Option<String>,
        about: Option<String>,
        picture: bool,
    ) {
        if let Some(name) = name {
            let _ = self.archive.set_meta("me_name", &name);
            self.own.name = Some(name);
        }
        if let Some(about) = about {
            let _ = self.archive.set_meta("me_about", &about);
            self.own.about = Some(about).filter(|about| !about.is_empty());
        }
        if picture {
            let me = self.me();
            let _ = std::fs::remove_file(self.avatar_file(&me, false));
            let _ = std::fs::remove_file(self.avatar_file(&me, true));
            self.fetch_avatar(me.clone(), false, false);
            self.fetch_avatar(me, true, false);
        }
        self.emit(self.me_event());
    }
}

impl Worker {
    /// Canonical id used for our account.
    pub(super) fn me(&self) -> String {
        self.own
            .pn
            .clone()
            .or_else(|| self.own.lid.clone())
            .unwrap_or_else(|| "me".to_owned())
    }

    /// Our identity for the interface, with the privacy id that mentions
    /// of us may carry instead of the phone number.
    pub(super) fn me_event(&self) -> Event {
        Event::Me {
            id: self.me(),
            lid: self.own.lid.clone(),
            name: self.own.name.clone(),
            about: self.own.about.clone(),
        }
    }

    pub(super) fn is_me(&self, id: &str) -> bool {
        self.own.pn.as_deref() == Some(id) || self.own.lid.as_deref() == Some(id)
    }

    // --- ids -------------------------------------------------------------

    pub(super) fn learn_lid(&mut self, lid: &str, pn: &str) {
        if lid.is_empty() || pn.is_empty() {
            return;
        }
        if self.lid_to_pn.get(lid).is_some_and(|known| known == pn) {
            return;
        }
        // Statuses filed under the privacy id move to the number with it.
        let statuses_moved = self
            .archive
            .has_statuses_from(&format!("{lid}@lid"))
            .unwrap_or(false);
        let changed = match self.archive.put_lid(lid, pn) {
            Ok(changed) => changed,
            Err(error) => {
                log::warn!("could not remember an id mapping: {error}");
                return;
            }
        };
        self.lid_to_pn.insert(lid.to_owned(), pn.to_owned());
        let chat = format!("{pn}@s.whatsapp.net");
        let lid_chat = format!("{lid}@lid");
        // What is sent next still follows what is on its way.
        for line in [
            &mut self.send_turns,
            &mut self.sticker_sends.turns,
            &mut self.sticker_sends.filings,
        ] {
            if let Some(last) = line.remove(&lid_chat) {
                line.entry(chat.clone()).or_insert(last);
            }
        }
        let blocks_changed = self.blocklist.ids.as_mut().is_some_and(|ids| {
            let removed = ids.remove(&lid_chat);
            if removed {
                ids.insert(chat.clone());
            }
            removed
        });
        if changed || blocks_changed {
            // Separate events could expose either the old or the new id
            // without its lock for one frame. Apply both snapshots together.
            self.emit_chats_mapped(Some((lid_chat.clone(), chat.clone())));
        }
        if statuses_moved {
            self.emit_statuses();
        }
        match self.archive.removed_message_ids(&chat) {
            Ok(ids) => {
                for id in ids {
                    for alias in [&chat, &lid_chat] {
                        self.emit(Event::MessageDeleted {
                            chat: alias.clone(),
                            id: id.clone(),
                        });
                    }
                }
            }
            Err(_) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not refresh deleted messages")
                    .into_owned(),
            )),
        }
        // Receipts filed under the privacy id may name messages archived
        // under the phone number.
        for id in self.archive.waiting_receipts(&chat).unwrap_or_default() {
            self.settle_early_receipts(&chat, &id);
        }
        let mapped = self.canonical_str(&lid_chat);
        for id in self.early.rekey(&lid_chat, &mapped) {
            if matches!(self.archive.message(&mapped, &id), Ok(Some(_))) {
                self.settle_early_events(&mapped, &id);
                self.emit_message(&mapped, &id);
                self.emit_chat(&mapped);
            }
        }
        if self.receipts_watch.is_some() {
            self.emit_receipts();
        }
    }

    pub(super) fn learn_pair(&mut self, a: &Jid, b: &Jid) {
        let (a, b) = (Self::account_jid(a), Self::account_jid(b));
        if a.is_lid() && b.is_pn() {
            self.learn_lid(a.user_base(), b.user_base());
        } else if a.is_pn() && b.is_lid() {
            self.learn_lid(b.user_base(), a.user_base());
        }
    }

    pub(super) fn learn_source(&mut self, source: &MessageSource) {
        if let Some(alt) = &source.sender_alt {
            let sender = source.sender.clone();
            self.learn_pair(&sender, alt);
        }
        if let Some(alt) = &source.recipient_alt {
            let chat = source
                .recipient
                .clone()
                .unwrap_or_else(|| source.chat.clone());
            self.learn_pair(&chat, alt);
        }
    }

    /// The ordinary account a JID belongs to. A business on WhatsApp's Cloud
    /// API sends from a hosted device (`:99@hosted`, `:99@hosted.lid`), and
    /// the library leaves that server on the message's chat; filed as it is,
    /// the business's answers land in a chat of their own, called "Unknown".
    pub(super) fn account_jid(jid: &Jid) -> std::borrow::Cow<'_, Jid> {
        if jid.server.user_server() == jid.server {
            std::borrow::Cow::Borrowed(jid)
        } else {
            std::borrow::Cow::Owned(jid.to_user_jid())
        }
    }

    /// Returns the archive id for a JID, resolving known privacy ids.
    pub(super) fn canonical(&self, jid: &Jid) -> String {
        let jid = Self::account_jid(jid);
        if jid.is_lid()
            && let Some(pn) = self.lid_to_pn.get(jid.user_base())
        {
            let pn = format!("{pn}@s.whatsapp.net");
            return if self.is_me(&pn) { self.me() } else { pn };
        }
        let id = jid.to_non_ad_string();
        if self.is_me(&id) {
            return self.me();
        }
        id
    }

    pub(super) fn canonical_str(&self, id: &str) -> String {
        match id.parse::<Jid>() {
            Ok(jid) => self.canonical(&jid),
            Err(_) => id.to_owned(),
        }
    }

    /// The archive id of the chat a message belongs in. A contact's message
    /// to one of their broadcast lists arrives addressed to the list, and
    /// WhatsApp shows it in the chat with that contact, so it goes there.
    /// Our own messages to a list stay under the list, as they always have.
    ///
    /// A recovered list message can come back without its sender. It goes
    /// where its placeholder waits, and is not filed at all when there is
    /// none, rather than under the list: `None`.
    pub(super) fn message_chat(&self, info: &MessageInfo) -> Option<String> {
        let source = &info.source;
        let Some(list) = received_through_list(source) else {
            return Some(self.canonical(&source.chat));
        };
        let owner = self.canonical(
            source
                .broadcast_list_owner
                .as_ref()
                .unwrap_or(&source.sender),
        );
        if Self::jid_of(&owner).is_some_and(|jid| jid.is_pn() || jid.is_lid()) {
            return Some(owner);
        }
        self.archive
            .broadcast_list_chat(&list, &info.id)
            .ok()
            .flatten()
    }

    /// Files a received broadcast-list message with the list it came
    /// through. A read or reaction our phone sent for it before it arrived
    /// waits under the list, and moves to the chat the message goes in
    /// before filing. What was removed from the list chat an earlier
    /// version kept, the chat cleared or deleted past it, or the message
    /// deleted there, does not come back in the sender's chat. A message
    /// the sender's chat already holds, such as a placeholder waiting for
    /// it, is not coming back, so it still fills in.
    pub(super) fn archive_list_message(
        &mut self,
        list: Option<String>,
        message: Message,
        raw: Option<Vec<u8>>,
        push_name: Option<&str>,
        poll_baseline: bool,
    ) {
        let (chat, id) = (message.chat.clone(), message.id.clone());
        if let Some(list) = &list {
            let held = matches!(self.archive.message(&chat, &id), Ok(Some(_)));
            if !held && self.removed_from_chat(list, &id, message.timestamp) {
                return;
            }
            if let Some(played) = self.early.take_read(list, &id) {
                self.early.wait_read(&chat, &id, played);
            }
            for mut reaction in self.early.take_reactions(list, &id) {
                reaction.chat = chat.clone();
                self.early.wait_reaction(reaction);
            }
        }
        self.archive_message(message, raw, push_name, poll_baseline);
        if let Some(list) = list
            && let Err(error) = self.archive.set_broadcast_list(&chat, &id, &list)
        {
            log::warn!("could not remember a broadcast list: {error}");
        }
    }

    /// Server updates and the blocklist may name a privacy id before a message
    /// teaches the UI its mapping. Consult the library's persisted mapping too.
    pub(super) async fn canonical_sync_chat(&mut self, jid: &Jid) -> String {
        let jid = Self::account_jid(jid);
        let jid: &Jid = &jid;
        if jid.is_lid()
            && !self.lid_to_pn.contains_key(jid.user_base())
            && let Some(client) = self.client.clone()
        {
            match client.get_lid_pn_entry(jid).await {
                Ok(Some(entry)) => self.learn_lid(&entry.lid, &entry.phone_number),
                Ok(None) => log::debug!("privacy mapping not yet available"),
                Err(_) => log::warn!("could not resolve privacy mapping"),
            }
        }
        self.canonical(jid)
    }

    /// A direct chat addressed by a privacy id with no sender or recipient
    /// beside it is filed under that id unless the mapping is known. The
    /// library may know it when we do not, so ask it before filing, or the
    /// chat is split in two and the half under the privacy id can only be
    /// called "Unknown" (#1257).
    pub(super) async fn resolve_lid_chat(&mut self, chat: &Jid) {
        let chat = Self::account_jid(chat);
        let chat: &Jid = &chat;
        if !chat.is_lid() || self.lid_to_pn.contains_key(chat.user_base()) {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        match client.get_lid_pn_entry(chat).await {
            Ok(Some(entry)) => self.learn_lid(&entry.lid, &entry.phone_number),
            Ok(None) => log::debug!("privacy mapping not yet available for a message's chat"),
            Err(_) => log::warn!("could not resolve privacy mapping"),
        }
    }

    pub(super) fn jid_of(id: &str) -> Option<Jid> {
        id.parse().ok()
    }

    // --- names -----------------------------------------------------------

    pub(super) fn contact_name(&self, id: &str) -> Option<String> {
        self.contacts.get(id).and_then(Contact::label)
    }

    /// Resolves a name for a quote or mention.
    pub(super) fn name_for(&self, id: &str) -> Option<String> {
        if self.is_me(id) || id == self.me() {
            return Some("You".to_owned());
        }
        if let Some(name) = self.contact_name(id) {
            return Some(name);
        }
        crate::model::phone_of(id).map(crate::util::phone)
    }

    /// The name each person `base` mentions goes by here, keyed by the user
    /// part its `@` token shows: their contact name, else the name on their
    /// profile, else their formatted number. Our own mention is our profile
    /// name, never "You", which would read as the forwarder. A privacy id
    /// with none of these keeps its token.
    pub(super) fn forward_mention_names(&self, base: &wa::Message) -> Vec<(String, String)> {
        let nonempty = |name: &Option<String>| name.clone().filter(|name| !name.is_empty());
        mentioned_of(base)
            .into_iter()
            .filter_map(|jid| {
                let user = jid.split('@').next().filter(|user| !user.is_empty())?;
                let id = self.canonical_str(&jid);
                let phone = || crate::model::phone_of(&id).map(crate::util::phone);
                let name = if id == self.me() || self.is_me(&id) {
                    nonempty(&self.own.name).or_else(phone)
                } else {
                    let contact = self.contacts.get(&id).or_else(|| self.contacts.get(&jid));
                    contact
                        .and_then(|contact| {
                            nonempty(&contact.full_name).or_else(|| nonempty(&contact.push_name))
                        })
                        .or_else(phone)
                }?;
                Some((user.to_owned(), name))
            })
            .collect()
    }

    /// Returns the best current chat name.
    pub(super) fn chat_name(&self, id: &str, push_name: Option<&str>) -> String {
        if id == self.me() {
            return "You".to_owned();
        }
        if let Some(name) = self
            .contacts
            .get(id)
            .and_then(|contact| contact.full_name.clone())
            .filter(|name| !name.is_empty())
        {
            return name;
        }
        if let Some(digits) = crate::model::phone_of(id) {
            return crate::util::phone(digits);
        }
        if let Some(name) = push_name
            .filter(|name| !name.is_empty())
            .or_else(|| self.contacts.get(id)?.push_name.as_deref())
        {
            return format!("~{name}");
        }
        fallback_name(id)
    }

    pub(super) fn remember_push_name(&mut self, id: &str, push_name: &str) {
        if push_name.is_empty() || id == self.me() {
            return;
        }
        let contact = self
            .contacts
            .entry(id.to_owned())
            .or_insert_with(|| Contact {
                id: id.to_owned(),
                full_name: None,
                first_name: None,
                push_name: None,
                saved: false,
            });
        if contact.push_name.as_deref() == Some(push_name) {
            return;
        }
        contact.push_name = Some(push_name.to_owned());
        let contact = contact.clone();
        if let Err(error) = self.archive.upsert_contact(&contact) {
            log::warn!("could not save a contact: {error}");
        }
        self.emit(Event::Contacts(vec![contact]));
        self.refresh_chat_name(id);
    }

    /// Sends a new display name and About text; each `None` stays as it is.
    pub(super) fn set_profile(&mut self, name: Option<String>, about: Option<String>) {
        let Some(client) = self.client.clone() else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Connect to WhatsApp to change your profile.")
                    .into_owned(),
            ));
            return;
        };
        let session = self.account_session;
        let commands = self.commands.clone();
        let locale = self.locale;

        tokio::spawn(async move {
            let profile = client.profile();
            let mut saved_name = None;
            if let Some(name) = name {
                match profile.set_push_name(&name).await {
                    Ok(outcome) => {
                        if let whatsapp_rust::PushNameOutcome::SyncPending { source } = outcome {
                            log::warn!("name changed, but not yet synced to the phone: {source}");
                        }
                        saved_name = Some(name);
                    }
                    Err(error) => {
                        let _ = commands.send(Command::ProfileFailed {
                            session,
                            error: crate::i18n::gettext(
                                locale,
                                "Could not change your name: {error}",
                            )
                            .replace("{error}", &error.to_string()),
                        });
                    }
                }
            }
            let mut saved_about = None;
            if let Some(about) = about {
                match profile.set_status_text(&about).await {
                    Ok(()) => saved_about = Some(about),
                    Err(error) => {
                        let _ = commands.send(Command::ProfileFailed {
                            session,
                            error: crate::i18n::gettext(
                                locale,
                                "Could not change your About: {error}",
                            )
                            .replace("{error}", &error.to_string()),
                        });
                    }
                }
            }
            if saved_name.is_some() || saved_about.is_some() {
                let _ = commands.send(Command::ProfileSaved {
                    session,
                    name: saved_name,
                    about: saved_about,
                    picture: false,
                });
            }
        });
    }

    pub(super) fn remember_identity(
        &mut self,
        pn: Option<Jid>,
        lid: Option<Jid>,
        name: Option<String>,
    ) {
        if let Some(pn) = pn {
            let pn = pn.to_non_ad_string();
            let _ = self.archive.set_meta("me_pn", &pn);
            self.own.pn = Some(pn);
        }
        if let Some(lid) = lid {
            let lid = lid.to_non_ad_string();
            let _ = self.archive.set_meta("me_lid", &lid);
            self.own.lid = Some(lid);
        }
        if let (Some(pn), Some(lid)) = (self.own.pn.clone(), self.own.lid.clone())
            && let (Some(pn), Some(lid)) = (Self::jid_of(&pn), Self::jid_of(&lid))
        {
            self.learn_pair(&lid, &pn);
        }
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            let _ = self.archive.set_meta("me_name", &name);
            self.own.name = Some(name);
        }
        self.emit(self.me_event());
    }

    pub(super) fn on_contact_update(&mut self, update: &wa_events::ContactUpdate) {
        if let (Some(lid), Some(pn)) = (&update.action.lid_jid, &update.action.pn_jid)
            && let (Some(lid), Some(pn)) = (Self::jid_of(lid), Self::jid_of(pn))
        {
            self.learn_pair(&lid, &pn);
        }
        let id = self.canonical(&update.jid);
        let name = update
            .action
            .full_name
            .clone()
            .or_else(|| update.action.first_name.clone())
            .filter(|name| !name.is_empty());
        let first_name = update
            .action
            .first_name
            .clone()
            .filter(|first| name.is_some() && !first.is_empty());
        let contact = self.contacts.entry(id.clone()).or_insert_with(|| Contact {
            id: id.clone(),
            saved: false,
            ..Contact::default()
        });
        // This is the phone's address book, so the person is a saved contact.
        let saved = !contact.saved;
        contact.saved = true;
        if contact.full_name == name && contact.first_name == first_name && !saved {
            return;
        }
        contact.full_name = name;
        contact.first_name = first_name;
        let contact = contact.clone();
        if let Err(error) = self.archive.upsert_contact(&contact) {
            log::warn!("could not save a contact: {error}");
        }
        self.emit(Event::Contacts(vec![contact]));
        self.refresh_chat_name(&id);
    }

    /// The phone's address book no longer has this person: they leave a
    /// status audience made of saved contacts. Their name stays, as the
    /// chat list still shows it.
    pub(super) fn on_contact_removed(&mut self, jid: &Jid) {
        let id = self.canonical(jid);
        if let Some(contact) = self.contacts.get_mut(&id) {
            contact.saved = false;
        }
        if let Err(error) = self.archive.set_contact_saved(&id, false) {
            log::warn!("could not mark a contact removed: {error}");
        }
    }

    // --- commands --------------------------------------------------------

    /// Saves a validated contact through the current account and tags its asynchronous completion.
    pub(super) fn save_contact(
        &mut self,
        id: String,
        full_name: String,
        first_name: Option<String>,
        to_phone: bool,
    ) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&id)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let commands = self.commands.clone();
        let generation = self.contact_generation;
        tokio::spawn(async move {
            let error = client
                .chat_actions()
                .save_contact(&jid, Some(full_name.clone()), first_name.clone(), to_phone)
                .await
                .err()
                .map(|error| error.to_string());
            let _ = commands.send(Command::ContactSaved {
                generation,
                id,
                name: full_name,
                first_name,
                error,
            });
        });
    }

    /// The privacy id this worker learned for a member it files under their
    /// phone number, which the library may not know: history imports teach
    /// only this worker.
    pub(super) fn known_lid(&self, sender: &Jid) -> Option<String> {
        if !sender.is_pn() {
            return None;
        }
        self.lid_to_pn
            .iter()
            .find(|(_, pn)| **pn == sender.user)
            .map(|(lid, _)| lid.clone())
    }
}

impl Worker {
    /// Keeps the account's about text and shows it.
    pub(super) fn me_info(&mut self, about: Option<String>) {
        self.own.about = about;
        match &self.own.about {
            Some(about) => {
                let _ = self.archive.set_meta("me_about", about);
            }
            None => {
                let _ = self.archive.set_meta("me_about", "");
            }
        }
        self.emit(self.me_event());
    }
}
