//! Group metadata and group administration requests.

use super::*;

/// Group metadata requests, and the generations that keep a stale answer from undoing a newer change.
#[derive(Default)]
pub(super) struct GroupInfoState {
    /// Groups queued or already requested. Queries are rate-limited.
    pub(super) requested: HashSet<String>,
    /// Pending group metadata queue.
    pub(super) queue: std::collections::VecDeque<String>,
    /// Group metadata attempt counts.
    pub(super) tries: HashMap<String, u32>,
    /// Next retry time for failed group metadata requests.
    pub(super) retry: Vec<(Instant, String)>,
    /// Superseded metadata operations cannot update the archive or retry queue.
    pub(super) generation: HashMap<String, u64>,
    /// Bumped whenever a leave is confirmed. `query_group_info` runs in a
    /// spawned task, so metadata asked for before the leave can land after it;
    /// the snapshot carries the generation it was issued in and a stale one
    /// cannot resurrect the chat.
    pub(super) leave_generation: HashMap<String, u64>,
    /// Bumped whenever a rename made here is confirmed, for the same reason:
    /// metadata asked for before it must not bring the old subject back.
    pub(super) subject_generation: HashMap<String, u64>,
    /// Bumped whenever a permission or member change made here is accepted:
    /// metadata asked for before it (the library joins a query already in
    /// flight) must not bring the old permissions or members back.
    pub(super) settings_generation: HashMap<String, u64>,
    /// Description notices must outlive metadata requested before they arrived.
    pub(super) description_generation: HashMap<String, u64>,
}

impl Worker {
    /// Asks for a group's new photo.
    pub(super) fn pick_group_picture(&mut self, chat: ChatId) {
        if !self.may_edit_group(&chat) {
            return;
        }
        let commands = self.commands.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Choose a group photo"))
                .add_filter(
                    crate::i18n::gettext(locale, "Images"),
                    &["jpg", "jpeg", "png", "webp", "gif"],
                )
                .pick_file()
            else {
                return;
            };
            match profile_picture_jpeg(&path) {
                Ok(jpeg) => {
                    let _ = commands.send(Command::SetGroupPicture {
                        chat,
                        jpeg: Some(jpeg),
                    });
                }
                Err(error) => {
                    let _ = events.send(Event::Error(
                        crate::i18n::gettext(locale, "Could not use this picture: {error}")
                            .replace("{error}", &sticker_failure(locale, &error)),
                    ));
                }
            }
            waker.wake();
        });
    }
}

impl Worker {
    /// Queues a group metadata request, at the front when `force` is true.
    pub(super) fn request_group_info(&mut self, id: &str, force: bool) {
        if force {
            // Invalidate in-flight replies as soon as a replacement is queued.
            *self.group_info.generation.entry(id.to_owned()).or_default() += 1;
            self.group_info.requested.remove(id);
            self.group_info.retry.retain(|(_, chat)| chat != id);
            self.group_info.queue.retain(|chat| chat != id);
            self.group_info.tries.remove(id);
        } else {
            if self.group_info.retry.iter().any(|(_, chat)| chat == id) {
                return;
            }
            let known = self.archive.chat(id).ok().flatten().is_some_and(|chat| {
                // Older archives used "Group" as an unknown placeholder.
                // Fetch it once to distinguish that from a real subject.
                !chat.name.trim().is_empty()
                    && (chat.group_subject_known || chat.name != "Group")
                    && !chat.participants.is_empty()
                    // Archives from before group editing do not know who may
                    // edit a group's info; a group we left has nothing to ask.
                    && (chat.info_locked.is_some() || chat.left)
                    && (chat.group_description.is_some() || chat.left)
                    // Nor its permissions and admins, before group management.
                    && (chat.group_settings.is_some() || chat.left)
            });
            if known {
                return;
            }
        }
        if !self.group_info.requested.insert(id.to_owned()) {
            return;
        }
        if force {
            self.group_info.queue.push_front(id.to_owned());
        } else {
            self.group_info.queue.push_back(id.to_owned());
        }
    }

    /// Group metadata retry delay.
    pub(super) fn group_retry_delay(tries: u32) -> Duration {
        Duration::from_secs(30 * 2u64.pow(tries.saturating_sub(1).min(5)))
            .min(Duration::from_secs(600))
    }

    /// Sends a limited number of group metadata requests per tick.
    pub(super) fn pump_group_info(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = {
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.group_info.retry)
                .into_iter()
                .partition(|(at, _)| *at <= now);
            self.group_info.retry = later;
            due.into_iter().map(|(_, id)| id).collect()
        };
        for id in due {
            if self.group_info.requested.insert(id.clone()) {
                self.group_info.queue.push_back(id);
            }
        }
        for _ in 0..2 {
            let Some(id) = self.group_info.queue.pop_front() else {
                return;
            };
            // A late failure can requeue a group deleted in the meantime.
            if self.archive.removal_point(&id).ok().flatten().is_some()
                && self.archive.chat(&id).ok().flatten().is_none()
            {
                self.group_info.requested.remove(&id);
                continue;
            }
            self.query_group_info(&id);
        }
    }

    /// Schedules metadata retry with backoff, or stops on permanent failure.
    pub(super) fn handle_failed_group(&mut self, chat: String, permanent: bool) {
        self.group_info.retry.retain(|(_, id)| id != &chat);
        self.group_info.requested.remove(&chat);
        if permanent {
            self.group_info.tries.remove(&chat);
            self.group_info.requested.insert(chat);
        } else {
            let tries = self.group_info.tries.entry(chat.clone()).or_insert(0);
            *tries += 1;
            if *tries <= 7 {
                self.group_info
                    .retry
                    .push((Instant::now() + Self::group_retry_delay(*tries), chat));
            } else {
                self.group_info.requested.insert(chat);
            }
        }
    }

    /// Requests metadata for one group.
    pub(super) fn query_group_info(&mut self, id: &str) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(id)) else {
            // Requeue until the link is available.
            self.group_info.requested.remove(id);
            let tries = self.group_info.tries.entry(id.to_owned()).or_insert(0);
            *tries += 1;
            self.group_info.retry.push((
                Instant::now() + Self::group_retry_delay(*tries),
                id.to_owned(),
            ));
            return;
        };
        let commands = self.commands.clone();
        let chat = id.to_owned();
        // Retries and forced refreshes each own their completion.
        let request_generation = self.group_info.generation.entry(chat.clone()).or_default();
        *request_generation += 1;
        let request_generation = *request_generation;
        // The answer can land after a leave confirmed while it was in flight.
        let leave_generation = self
            .group_info
            .leave_generation
            .get(id)
            .copied()
            .unwrap_or(0);
        // Likewise after a rename made here, which the answer may predate.
        let subject_generation = self
            .group_info
            .subject_generation
            .get(id)
            .copied()
            .unwrap_or(0);
        let description_generation = self
            .group_info
            .description_generation
            .get(id)
            .copied()
            .unwrap_or(0);
        let settings_generation = self
            .group_info
            .settings_generation
            .get(id)
            .copied()
            .unwrap_or(0);
        let me: Vec<String> = [self.own.pn.clone(), self.own.lid.clone()]
            .into_iter()
            .flatten()
            .collect();
        let lids = self.lid_to_pn.clone();
        tokio::spawn(async move {
            match client.groups().fetch_metadata(&jid).await {
                Ok(metadata) => {
                    let (participants, admin) =
                        new_group::group_members(&metadata.participants, &me, &lids);
                    let settings = group_admin::settings_of(&metadata, &lids);
                    let numbers = new_group::known_numbers(&metadata.participants);
                    if !numbers.is_empty() {
                        let _ = commands.send(Command::LearnNumbers(numbers));
                    }
                    let _ = commands.send(Command::GroupCommunityMeta {
                        chat: chat.clone(),
                        request_generation,
                        parent_group_jid: metadata
                            .parent_group_jid
                            .as_ref()
                            .map(ToString::to_string),
                        is_parent_group: metadata.is_parent_group,
                        is_default_sub_group: metadata.is_default_sub_group,
                    });
                    let _ = commands.send(Command::GroupInfo {
                        leave_generation,
                        chat,
                        // Empty subjects leave cached titles intact and retry.
                        name: Some(metadata.subject.clone().unwrap_or_default()),
                        description: metadata
                            .description
                            .filter(|text| !text.trim().is_empty())
                            .unwrap_or_default(),
                        description_generation,
                        request_generation,
                        participants,
                        read_only: metadata.is_announcement && !admin,
                        // GroupEphemeralSettings carries a trigger mode, not a
                        // timestamp; a zero setting timestamp keeps later
                        // authoritative updates (protocol messages) able to
                        // override the value fetched here.
                        ephemeral_expiration: metadata
                            .ephemeral
                            .as_ref()
                            .and_then(|value| value.expiration),
                        ephemeral_setting_timestamp: None,
                        info_locked: metadata.is_locked,
                        admin,
                        subject_generation,
                        settings,
                        settings_generation,
                    });
                }
                Err(error) => {
                    let text = error.to_string();
                    // Missing, forbidden, and unauthorized groups do not retry.
                    let permanent = ["item-not-found", "forbidden", "not-authorized"]
                        .iter()
                        .any(|word| text.contains(word));
                    log::warn!("could not fetch group metadata");
                    let _ = commands.send(Command::GroupInfoFailed {
                        chat,
                        permanent,
                        request_generation,
                    });
                }
            }
        });
    }

    /// Whether the archive says we may change this group's name and photo,
    /// telling the user when not. The dialog only offers the change when we
    /// may; this guards a change asked for just before the rights changed.
    pub(super) fn may_edit_group(&mut self, chat: &str) -> bool {
        let allowed = self
            .archive
            .chat(chat)
            .ok()
            .flatten()
            .is_some_and(|row| row.can_edit_info());
        if !allowed {
            self.emit(Event::Error(group_edit_refusal_text(self.locale)));
        }
        allowed
    }

    /// Renames a group on WhatsApp. An empty or unchanged name does nothing.
    ///
    /// The name changes here only once WhatsApp accepts it
    /// (`group_edited`), not optimistically: it shows in the chat list,
    /// notifications and the header, and a refused rename (a locked group, a
    /// revoked admin) would otherwise flash the new name everywhere and then
    /// take it back. The answer comes quickly, and the dialog says it is saving
    /// meanwhile.
    pub(super) fn set_group_name(&mut self, chat: ChatId, name: String) {
        let name = name.trim().to_owned();
        let Ok(Some(row)) = self.archive.chat(&chat) else {
            return;
        };
        if name.is_empty() || name == row.name {
            return;
        }
        if !self.may_edit_group(&chat) {
            return;
        }
        let Ok(subject) = whatsapp_rust::GroupSubject::new(name.clone()) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "A group name can have at most {} characters.")
                    .replacen("{}", &crate::model::GROUP_NAME_LIMIT.to_string(), 1),
            ));
            return;
        };
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Connect to WhatsApp to change the group's name.",
                )
                .into_owned(),
            ));
            return;
        };
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        let session = self.account_session;
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = client
                .groups()
                .set_subject(jid, subject)
                .await
                .map_err(|error| error.to_string());
            let _ = commands.send(Command::GroupEdited {
                chat,
                edit: GroupEdit::Name(name),
                session,
                result,
            });
            waker.wake();
        });
    }

    /// Changes the group's description, or removes it when `description` is
    /// empty, once WhatsApp accepts.
    pub(super) fn set_group_description(&mut self, chat: ChatId, description: String) {
        let description = description.trim().to_owned();
        let Ok(Some(row)) = self.archive.chat(&chat) else {
            return;
        };
        if description == row.group_description.as_deref().unwrap_or_default().trim() {
            return;
        }
        if !self.may_edit_group(&chat) {
            return;
        }
        let text = if description.is_empty() {
            None
        } else if let Ok(text) = whatsapp_rust::GroupDescription::new(description.clone()) {
            Some(text)
        } else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "A group description can have at most {} characters.",
                )
                .replacen(
                    "{}",
                    &crate::model::GROUP_DESCRIPTION_LIMIT.to_string(),
                    1,
                ),
            ));
            return;
        };
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Connect to WhatsApp to change the group's description.",
                )
                .into_owned(),
            ));
            return;
        };
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        let session = self.account_session;
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = client
                .groups()
                .set_description(jid, text, whatsapp_rust::PreviousDescription::Resolve)
                .await
                .map_err(|error| error.to_string());
            let _ = commands.send(Command::GroupEdited {
                chat,
                edit: GroupEdit::Description(description),
                session,
                result,
            });
            waker.wake();
        });
    }

    /// Sets the group's photo to a prepared JPEG, or removes it.
    pub(super) fn set_group_picture(&mut self, chat: ChatId, jpeg: Option<Vec<u8>>) {
        if !self.may_edit_group(&chat) {
            return;
        }
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Connect to WhatsApp to change the group's photo.",
                )
                .into_owned(),
            ));
            return;
        };
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        match &jpeg {
            Some(jpeg) => self.group_pictures_sent.insert(chat.clone(), jpeg.clone()),
            None => self.group_pictures_sent.remove(&chat),
        };
        let session = self.account_session;
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let removed = jpeg.is_none();
            let result = match jpeg {
                Some(jpeg) => client.groups().set_profile_picture(jid, jpeg.into()).await,
                None => client.groups().remove_profile_picture(jid).await,
            }
            .map(|_| ())
            .map_err(|error| error.to_string());
            let _ = commands.send(Command::GroupEdited {
                chat,
                edit: GroupEdit::Picture { removed },
                session,
                result,
            });
            waker.wake();
        });
    }

    /// Applies WhatsApp's answer to a group name, photo or timer change.
    pub(super) fn group_edited(
        &mut self,
        chat: ChatId,
        edit: GroupEdit,
        result: Result<(), String>,
    ) {
        // A timer has its own saving state, so a rename in flight and a timer
        // change no longer clear each other.
        match &edit {
            GroupEdit::Timer(_) => self.timer_saving(&chat, false),
            GroupEdit::Name(_) | GroupEdit::Description(_) | GroupEdit::Picture { .. } => self
                .emit(Event::GroupSaving {
                    chat: chat.clone(),
                    saving: false,
                }),
        }
        let sent_picture = match edit {
            GroupEdit::Picture { .. } => self.group_pictures_sent.remove(&chat),
            GroupEdit::Name(_) | GroupEdit::Description(_) | GroupEdit::Timer(_) => None,
        };
        match (result, edit) {
            (Ok(()), GroupEdit::Name(name)) => {
                // Metadata asked for before now may still name the old subject.
                *self
                    .group_info
                    .subject_generation
                    .entry(chat.clone())
                    .or_default() += 1;
                let renamed_in_community = self.archive.rename_chat(&chat, &name).unwrap_or(false);
                self.emit_chat(&chat);
                if renamed_in_community {
                    self.emit_communities();
                }
            }
            (Ok(()), GroupEdit::Description(description)) => {
                // Metadata asked for before now may still hold the old text.
                *self
                    .group_info
                    .description_generation
                    .entry(chat.clone())
                    .or_default() += 1;
                let _ = self.archive.set_group_description(&chat, &description);
                self.emit_chat(&chat);
            }
            (Ok(()), GroupEdit::Picture { removed: false }) if sent_picture.is_some() => {
                self.show_sent_picture(chat, sent_picture.unwrap_or_default());
            }
            (Ok(()), GroupEdit::Picture { removed }) => self.refresh_avatar(chat, removed),
            // A group's timer is applied from the server's own group
            // notification, which carries the change's timestamp and actor,
            // and files the notice. The accepted IQ only refreshes the
            // metadata, so a newer change is never overwritten and no notice
            // is invented here.
            (Ok(()), GroupEdit::Timer(_)) => self.request_group_info(&chat, true),
            (Err(error), edit) => {
                let refused = group_edit_refused(&error);
                log::warn!(
                    "could not change group info ({})",
                    if refused { "refused" } else { "failed" }
                );
                let timer = matches!(&edit, GroupEdit::Timer(_));
                let locale = self.locale;
                self.emit(Event::Error(if refused {
                    // The refusal names what was being changed: a timer has
                    // nothing to do with the group's name and photo. The
                    // window translates the timer's two keys where it
                    // receives them.
                    if timer {
                        "Only admins can change disappearing messages.".to_owned()
                    } else {
                        group_edit_refusal_text(locale)
                    }
                } else {
                    match edit {
                        GroupEdit::Name(_) => {
                            crate::i18n::gettext(locale, "Could not rename the group.").into_owned()
                        }
                        GroupEdit::Description(_) => crate::i18n::gettext(
                            locale,
                            "Could not change the group's description.",
                        )
                        .into_owned(),
                        GroupEdit::Picture { removed: false } => {
                            crate::i18n::gettext(locale, "Could not change the group's photo.")
                                .into_owned()
                        }
                        GroupEdit::Picture { removed: true } => {
                            crate::i18n::gettext(locale, "Could not remove the group's photo.")
                                .into_owned()
                        }
                        GroupEdit::Timer(_) => "Could not change disappearing messages.".to_owned(),
                    }
                }));
                if refused {
                    // Our rights changed without our knowing: learn them, so
                    // the dialog stops offering what WhatsApp refuses.
                    self.request_group_info(&chat, true);
                }
            }
        }
    }

    /// Tells the phone we are leaving, then keeps the local history.
    ///
    /// A group goes through the group API and a channel through the newsletter
    /// API. Leaving does not delete anything here: the chat stays with its
    /// messages, and only stops accepting new ones.
    pub(super) async fn leave_group(&mut self, chat: ChatId, archive: bool) {
        let channel = chat.ends_with("@newsletter");
        if !channel && ChatKind::from_id(&chat) != ChatKind::Group {
            return;
        }
        // Leaving is a phone action. Without a connection nothing is changed
        // here, so a later reconnect does not leave a chat that still counts
        // us as a member.
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(if channel {
                crate::i18n::gettext(self.locale, "Could not leave the channel.").into_owned()
            } else {
                crate::i18n::gettext(self.locale, "Could not leave the group.").into_owned()
            }));
            self.emit_chat(&chat);
            return;
        };
        let result = if channel {
            client
                .newsletter()
                .leave(&jid)
                .await
                .map_err(|error| error.to_string())
        } else {
            client
                .groups()
                .leave(jid)
                .await
                .map_err(|error| error.to_string())
        };
        if let Err(error) = result {
            if channel {
                log::warn!("could not leave channel: {error}");
            } else {
                log::warn!("could not leave group: {error}");
            }
            self.emit(Event::Error(if channel {
                crate::i18n::gettext(self.locale, "Could not leave the channel.").into_owned()
            } else {
                crate::i18n::gettext(self.locale, "Could not leave the group.").into_owned()
            }));
            // The chat goes back to what the archive says, which rolls back
            // the optimistic mark the interface made when the menu was used.
            self.emit_chat(&chat);
            return;
        }
        self.finish_leave(&chat, archive);
    }

    /// Marks the chat as one we can no longer post in, once the phone agreed.
    pub(super) fn finish_leave(&mut self, chat: &str, archive: bool) {
        // Any metadata already in flight belongs to the state before this.
        *self
            .group_info
            .leave_generation
            .entry(chat.to_owned())
            .or_default() += 1;
        let Ok(Some(row)) = self.archive.chat(chat) else {
            return;
        };
        let participants: Vec<_> = row
            .participants
            .into_iter()
            .filter(|id| !self.is_me(id))
            .collect();
        let _ = self.archive.set_group_info(chat, None, &participants, true);
        // A mark of its own, so a later metadata refresh cannot make the chat
        // writable again or bring Leave back.
        let _ = self.archive.set_left(chat, true);
        if archive {
            self.archive_on_phone(chat, true);
        }
        self.emit_chat(chat);
    }
}
