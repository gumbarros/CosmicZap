//! Handles commands from the interface.

use super::*;

impl Worker {
    /// Applies a UI or task command after checking current send permissions.
    pub(super) async fn handle_command(&mut self, command: Command) {
        let destination = match &command {
            Command::SendText { chat, .. }
            | Command::ReplyInteractive { chat, .. }
            | Command::SendVoice { chat, .. }
            | Command::SendFiles { chat, .. }
            | Command::SendImage { chat, .. }
            | Command::SendSticker { chat, .. }
            | Command::SendGif { chat, .. }
            | Command::SendLocation { chat, .. }
            | Command::SendContact { chat, .. }
            | Command::CreatePoll { chat, .. } => Some(chat),
            // A batch goes to every recipient or to none of them.
            Command::Forward { to_chats, .. } => to_chats
                .iter()
                .find(|chat| !self.forward_writable(chat))
                .or_else(|| to_chats.first()),
            Command::React { chat, .. }
            | Command::VotePoll { chat, .. }
            | Command::EditText { chat, .. }
            | Command::SendStickerPack { chat, .. }
            | Command::StickerMade {
                chat: Some(chat), ..
            } if self.blocklist.contains(&self.canonical_str(chat)) => Some(chat),
            _ => None,
        };
        let writable = |chat: &str| match &command {
            Command::Forward { .. } => self.forward_writable(chat),
            _ => self.destination_writable(chat),
        };
        if let Some(chat) = destination
            && !writable(chat)
        {
            if self.blocklist.contains(&self.canonical_str(chat)) {
                self.refuse_blocked(command);
                return;
            }
            let error =
                crate::i18n::gettext(self.locale, "This conversation is read-only in CosmicZap")
                    .into_owned();
            if matches!(&command, Command::CreatePoll { .. }) {
                self.emit(Event::PollCreated {
                    chat: chat.clone(),
                    error: Some(error),
                });
            } else {
                self.emit(Event::Error(error));
            }
            return;
        }
        match command {
            Command::ResolveMessageSecret {
                session,
                chat,
                sender,
                message,
                reply,
            } => {
                let _ = reply.send(self.resolve_message_secret(session, &chat, &sender, &message));
            }
            Command::ReactionSent {
                session,
                chat,
                message,
                succeeded,
            } => {
                if session == self.account_session {
                    self.reaction_sent(chat, message, succeeded);
                }
            }
            Command::FetchBlocklist => self.fetch_blocklist(),
            Command::SetBlocked { chat, blocked } => self.set_blocked(chat, blocked),
            Command::BlocklistFetched { generation, result } => {
                self.blocklist_fetched(generation, result).await
            }
            Command::BlockedSet {
                generation,
                chat,
                blocked,
                result,
            } => self.blocked_set(generation, chat, blocked, result),
            Command::StartCall {
                chat,
                video,
                generation,
                cancel,
            } => self.start_call(chat, video, generation, cancel).await,
            Command::JoinCallLink {
                token,
                video,
                generation,
                cancel,
            } => self.join_call_link(token, video, generation, cancel).await,
            Command::AnswerCall => self.answer_call().await,
            Command::DeclineCall => self.decline_call().await,
            Command::HangupCall => self.hangup_call().await,
            Command::SetCallMuted(muted) => self.set_call_muted(muted).await,
            Command::SetCallSpeakerMuted(muted) => self.set_call_speaker_muted(muted),
            Command::SetCallCamera(on) => self.set_call_camera(on).await,
            Command::SetCallMicrophone(device) => self.set_call_microphone(device),
            Command::SetCallSpeaker(device) => self.set_call_speaker(device),
            Command::SetCallCameraDevice(device) => self.set_call_camera_device(device).await,
            Command::RefreshCallDevices => {
                self.emit_call_devices().await;
            }
            Command::LoadCallLog => self.emit_call_log(),
            Command::ClearCallLog { through, session } => {
                if session == self.account_session {
                    self.clear_call_log(through);
                }
            }
            Command::LoadStatuses => self.emit_statuses(),
            Command::SendStatusText {
                attempt,
                text,
                background,
            } => self.send_status_text(attempt, text, background),
            Command::SendStatusImage {
                attempt,
                path,
                caption,
            } => self.send_status_image(attempt, path, caption),
            Command::PickStatusImage { token } => self.pick_status_image(token),
            Command::MarkStatusViewed {
                id,
                sender,
                receipts,
            } => self.mark_status_viewed(id, sender, receipts),
            Command::FetchStatusMedia { id } => self.fetch_status_media(id),
            Command::StatusPosted {
                session,
                attempt,
                id,
                content,
                background,
            } => {
                // A post that finished after a logout belongs to the account
                // that went away, not the one linked now.
                if session == self.account_session {
                    self.status_posted(attempt, id, content, background);
                }
            }
            Command::StatusDownloaded {
                session,
                id,
                result,
            } => {
                if session == self.account_session {
                    self.status_downloaded(id, result);
                }
            }
            Command::StatusFailed {
                session,
                attempt,
                error,
            } => {
                if session == self.account_session {
                    self.emit(Event::StatusFailed { attempt, error });
                }
            }
            Command::RefreshPoll { chat, message } => self.refresh_poll(chat, message),
            Command::PollHistoryFailed {
                chat,
                message,
                requested,
            } => {
                self.poll_history
                    .fail(&chat, &message, requested, Instant::now());
                self.emit_message(&chat, &message);
                self.pump_poll_history();
            }
            Command::CreatePoll { chat, draft } => self.create_poll(chat, draft),
            Command::PollCreated {
                chat,
                draft,
                result,
            } => self.poll_created(chat, draft, result),
            Command::VotePoll {
                chat,
                message,
                choices,
            } => self.vote_poll(chat, message, choices),
            Command::PollVoted {
                chat,
                message,
                choices,
                at,
                result,
            } => self.poll_voted(chat, message, choices, at, result),
            Command::PollDecoded { vote, choices } => self.poll_decoded(vote, choices),
            Command::SendText {
                chat,
                text,
                quoting,
                mentions,
                preview,
            } => self.send_text(chat, text, quoting, mentions, preview),
            Command::FetchLinkPreview { url } => self.fetch_link_preview(url),
            Command::SendContact {
                chat,
                contact,
                name,
            } => self.send_contact(chat, &contact, name),
            Command::SendLocation {
                chat,
                latitude,
                longitude,
                quoting,
            } => self.send_location(chat, latitude, longitude, quoting),
            Command::ReplyInteractive {
                chat,
                message,
                button,
                choice,
            } => {
                self.reply_interactive(chat, message, button, choice);
            }
            Command::Forward {
                from_chat,
                messages,
                to_chats,
            } => self.forward_to_chats(from_chat, messages, to_chats),
            Command::ForwardLimit {
                from_chat,
                messages,
            } => {
                let limit = self.forward_limit(&from_chat, &messages);
                self.emit(Event::ForwardLimit {
                    from_chat,
                    messages,
                    limit,
                });
            }
            // Stores the open chat's unsent text, or clears it when empty.
            Command::SaveDraft { chat, text } => {
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_secs() as i64)
                    .unwrap_or_default();
                if let Err(error) = self.archive.set_draft(&chat, &text, at) {
                    eprintln!("draft not stored: {error}");
                }
            }
            Command::Composing { chat, composing } => {
                let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
                    return;
                };
                tokio::spawn(async move {
                    let result = if composing {
                        client.chatstate().send_composing(&jid).await
                    } else {
                        client.chatstate().send_paused(&jid).await
                    };
                    if let Err(error) = result {
                        log::debug!("chat state not sent: {error}");
                    }
                });
            }
            Command::MarkRead { chat, receipts } => self.mark_read(chat, receipts),
            Command::MarkUnread(chat) => match self.archive.mark_unread(&chat) {
                Ok(marked) => {
                    self.emit_chat(&chat);
                    if marked {
                        self.pump_read_sync();
                    }
                }
                Err(error) => self.emit(Event::Error(error.to_string())),
            },
            Command::WatchReceipts(watch) => {
                self.receipts_watch = watch;
                self.emit_receipts();
            }
            Command::ReadSyncFinished {
                chat,
                through,
                success,
            } => {
                if !self
                    .read_sync
                    .finish(&chat, through, success, Instant::now())
                {
                    return;
                }
                if success {
                    let _ = self.archive.finish_read_sync(&chat, through);
                    self.pump_read_sync();
                }
            }
            Command::UnreadSyncFinished {
                chat,
                marked_at,
                success,
            } => {
                if !self
                    .read_sync
                    .finish_unread(&chat, marked_at, success, Instant::now())
                {
                    return;
                }
                if success {
                    let _ = self.archive.finish_unread_sync(&chat, marked_at);
                    self.pump_read_sync();
                }
            }
            Command::LoadChat { chat, before } => self.load_chat(chat, before),
            Command::SetChatExportAllowed(allowed) => {
                self.chat_export.allowed = allowed;
                if !allowed {
                    self.stop_chat_export().await;
                }
            }
            Command::ExportChat {
                request,
                chat,
                include_media,
            } => self.begin_chat_export(request, chat, include_media).await,
            Command::CancelChatExport => self.stop_chat_export().await,
            Command::ChatExportTarget {
                request,
                include_media,
                target,
            } => self.chat_export_target(request, include_media, target),
            Command::ChatExportProgress { request, counts } => {
                self.chat_export_progress(request, counts)
            }
            Command::ChatExportFinished { request, result } => {
                self.chat_export_finished(request, result)
            }
            Command::LoadPins(chat) => self.emit_pins(&chat),
            Command::FetchOlder { chat, explicit } => {
                let _ = self.fetch_older(chat, explicit, false);
            }
            Command::ReloadHistory { chat, message } => self.reload_history(chat, message),
            Command::SetHistoryPrefetch { on, focused } => {
                self.prefetch.configure(on, focused);
            }
            Command::LoadUntil { chat, id, before } => self.load_until(chat, id, before),
            Command::SearchMessages { query } => self.search_messages(query),
            Command::SearchChatMessages {
                chat,
                query,
                from,
                until,
            } => self.search_chat_messages(chat, query, from, until),
            Command::LoadStarred => self.emit_starred(),
            Command::SetStar {
                chat,
                message,
                starred,
            } => self.set_star(chat, message, starred),
            Command::Starred {
                chat,
                message,
                starred,
                generation,
                session,
                result,
            } => {
                if self.star_session != session
                    || self
                        .star_generation
                        .get(&(chat.clone(), message.clone()))
                        .copied()
                        != Some(generation)
                {
                    return;
                }
                if let Err(error) = &result {
                    self.emit(Event::Error(error.clone()));
                } else {
                    // Only a confirmed star reaches the archive, so the list
                    // never claims something WhatsApp refused. The time is the
                    // moment of this answer: an older phone event cannot undo it.
                    let written =
                        self.archive
                            .set_star(&chat, &message, starred, crate::util::now(), false);
                    match written {
                        Ok(true) => self.emit(Event::StarChanged {
                            chat,
                            message,
                            starred,
                            local: true,
                        }),
                        Ok(false) => {}
                        Err(error) => self.emit(Event::Error(error.to_string())),
                    }
                }
            }
            Command::ListChatShared { chat, request } => self.load_chat_media(chat, request),
            Command::EnsureChat { chat, name } => {
                let is_new = self.archive.chat(&chat).ok().flatten().is_none();
                if let Err(error) = self.archive.ensure_chat(&chat, &name) {
                    log::warn!("could not create the chat: {error}");
                } else if is_new
                    && ChatKind::from_id(&chat) == ChatKind::Direct
                    && let Some(expiration) = self.default_ephemeral_expiration()
                {
                    let timestamp = self
                        .archive
                        .meta("default_ephemeral_setting_timestamp")
                        .ok()
                        .flatten()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or_default();
                    let _ = self.archive.set_ephemeral(&chat, expiration, timestamp);
                }
            }
            Command::Download {
                manual,
                card,
                chat,
                message,
            } => self.download_media(chat, message, card, manual),
            Command::FetchAvatar { id, full, force } => self.fetch_avatar(id, full, force),
            Command::LoadChatMedia { chat, around } => self.emit_chat_media(chat, around),
            Command::EditText {
                chat,
                id,
                text,
                mentions,
            } => self.edit_text(chat, id, text, mentions),
            Command::EditSent {
                chat,
                id,
                edit,
                session,
            } => {
                if session == self.account_session {
                    // The chat may have moved to its phone number meanwhile.
                    let chat = self.canonical_str(&chat);
                    self.record_edit_id(&chat, &edit, &id);
                }
            }
            Command::EditSettled {
                chat,
                id,
                generation,
                accepted,
            } => self.edit_settled(chat, id, generation, accepted),
            Command::Revoke { chat, id } => self.revoke(chat, id),
            Command::RevokeAccepted { chat, id, files } => self.revoke_accepted(&chat, &id, files),
            Command::RevokeFailed {
                chat,
                id,
                restore,
                error,
            } => self.revoke_failed(&chat, &id, restore, error),
            Command::DeleteLocal { chat, id } => {
                self.delete_message_for_me(chat, id);
            }
            Command::MessageDeletedForMe {
                generation,
                chat,
                id,
                outcome,
            } => {
                if generation != self.privacy_generation {
                    return;
                }
                self.message_removals_in_flight
                    .remove(&(chat.clone(), id.clone()));
                match outcome {
                    MessageRemovalOutcome::Accepted => {
                        self.delete_message_here(&chat, &id);
                    }
                    MessageRemovalOutcome::Uncertain => self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Could not confirm the deletion. It will be retried after reconnecting",
                        )
                        .into_owned(),
                    )),
                }
            }
            Command::PickFiles { chat, documents } => {
                let commands = self.commands.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let paths = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Send to WhatsApp"))
                        .pick_files()
                        .unwrap_or_default();
                    let _ = commands.send(Command::Picked {
                        chat,
                        paths,
                        documents,
                    });
                });
            }
            Command::LoadStorageStats { token } => self.measure_storage(token, false),
            Command::ClearMediaCache { token } => self.measure_storage(token, true),
            Command::StorageMeasured {
                stats,
                token,
                cleared,
            } => {
                if cleared {
                    // The archive forgets the files that are gone, so they
                    // download again instead of drawing as broken.
                    self.relocate_media();
                }
                self.emit(Event::StorageStats {
                    stats,
                    token,
                    cleared,
                });
            }
            Command::Picked {
                chat,
                paths,
                documents,
            } => self.emit(Event::Picked {
                chat,
                paths,
                documents,
            }),
            Command::SendFiles {
                chat,
                paths,
                documents,
                view_once,
                caption,
                mentions,
                quoting,
            } => {
                self.send_files(
                    chat,
                    paths,
                    FileSendOptions {
                        documents,
                        view_once,
                    },
                    caption,
                    mentions,
                    quoting,
                );
            }
            Command::SendImage {
                chat,
                width,
                height,
                rgba,
                view_once,
                caption,
                mentions,
                quoting,
            } => self.send_pasted_image(
                chat, width, height, rgba, view_once, caption, mentions, quoting,
            ),
            Command::Outbound {
                chat,
                row,
                raw,
                turn,
            } => self.outbound(chat, *row, raw, turn),
            Command::SendSticker {
                chat,
                path,
                quoting,
            } => self.send_sticker(chat, path, quoting),
            Command::StickerFiled { pick, sticker } => self.sticker_filed(*pick, sticker),
            Command::StickerUploadFailed {
                chat,
                id,
                turn,
                error,
            } => self.sticker_upload_failed(&chat, &id, &turn, &error),
            Command::SaveSticker { path } => self.favorite_sticker(&path),
            Command::RemoveRecentSticker { path } => self.remove_recent_sticker(&path),
            Command::ForgetSticker { path } => self.unfavorite_sticker(&path),
            Command::FavoritePushed {
                hash,
                updated_at,
                result,
            } => self.favorite_pushed(&hash, updated_at, result),
            Command::FavoritesPushed => self.favorites_pushed(),
            Command::FavoriteFetched { hash, result } => self.favorite_fetched(&hash, result),
            Command::FavoritesRecovered { complete } => self.favorites_recovered(complete),
            Command::FirstNamesRecovered { complete } => self.first_names_recovered(complete),
            Command::BotNames {
                generation,
                names,
                failed,
            } => self.bot_names(generation, names, failed),
            Command::StarsRecovered { complete } => self.stars_recovered(complete),
            Command::WasaRootsRecovered {
                generation,
                complete,
            } => self.wasa_roots_recovered(generation, complete),
            Command::ImportStickerUrl { url } => {
                let commands = self.commands.clone();
                let packs = self.packs_dir();
                tokio::task::spawn_blocking(move || {
                    let result = super::super::sticker_import::import_signal_pack(&url, &packs);
                    let _ = commands.send(Command::StickerPackImported { result });
                });
            }
            Command::SetLocale(locale) => self.locale = locale,
            Command::SetProxy(setting) => {
                crate::proxy::configure(&setting);
                // Reconnect so the WhatsApp connection uses the new route.
                if self.handle.is_some() {
                    self.stop_bot().await;
                    self.start_bot().await;
                }
            }
            Command::SetPreferredDevices(devices) => self.preferred_devices = devices,
            Command::SetDownloadFolder(folder) => {
                // Interrupted downloads leave hidden staging files behind.
                if let Some(folder) = &folder
                    && self.cleaned_download_folders.insert(folder.clone())
                {
                    discard_attachment_staging(folder);
                    download_folders::discard_staging(folder, &self.dirs.id, self.me_pn.as_deref());
                }
                self.download_folder = folder;
            }
            Command::SetKeepChatsArchived(keep) => self.keep_chats_archived = keep,
            Command::Resumed => self.resumed(),
            Command::SetChatSound { chat, sound } => {
                if let Err(error) = self.archive.set_notification_sound(&chat, sound.as_ref()) {
                    log::warn!("could not store a chat's notification sound: {error}");
                }
                self.emit_chat(&chat);
            }
            Command::SetChatVoiceSpeed { chat, speed } => {
                if let Err(error) = self.archive.set_voice_speed(&chat, speed) {
                    log::warn!("could not store the chat's voice speed: {error}");
                }
                self.emit_chat(&chat);
            }
            Command::PickChatSound(chat) => {
                let root = crate::sounds::chat_root(&self.dirs.state);
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Choose a notification sound"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Audio"),
                            &["wav", "mp3", "ogg", "oga"],
                        )
                        .pick_file()
                    {
                        let result = crate::sounds::import(&path, &root);
                        let _ = events.send(Event::ChatSoundPicked { chat, result });
                        waker.wake();
                    }
                });
            }
            Command::PickDownloadFolder => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(
                            locale,
                            "Choose a folder for downloads",
                        ))
                        .pick_folder()
                    {
                        let _ = events.send(Event::DownloadFolderPicked(path));
                        waker.wake();
                    }
                });
            }
            Command::PickWallpaperImage => {
                let dirs = self.dirs.clone();
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Choose a wallpaper image"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Images"),
                            &["jpg", "jpeg", "png", "webp", "gif"],
                        )
                        .pick_file()
                    else {
                        return;
                    };
                    let result = crate::wallpaper::import(&path, &dirs.state);
                    let _ = events.send(Event::WallpaperImagePicked(result));
                    waker.wake();
                });
            }
            Command::RemoveWallpaperImage => crate::wallpaper::remove(&self.dirs.state),
            Command::SetProfile { name, about } => self.set_profile(name, about),
            Command::PickProfilePicture => {
                let commands = self.commands.clone();
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Choose a profile picture"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Images"),
                            &["jpg", "jpeg", "png", "webp", "gif"],
                        )
                        .pick_file()
                    else {
                        return;
                    };
                    match profile_picture_jpeg(&path) {
                        Ok(bytes) => {
                            let _ = commands.send(Command::SetProfilePicture(bytes));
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
            Command::SetProfilePicture(bytes) => {
                let Some(client) = self.client.clone() else {
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Connect to WhatsApp to change your profile picture.",
                        )
                        .into_owned(),
                    ));
                    return;
                };
                let commands = self.commands.clone();
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;
                tokio::spawn(async move {
                    match client.profile().set_profile_picture(bytes).await {
                        Ok(_) => {
                            let _ = commands.send(Command::ProfileSaved {
                                name: None,
                                about: None,
                                picture: true,
                            });
                        }
                        Err(error) => {
                            let _ = events.send(Event::Error(
                                crate::i18n::gettext(
                                    locale,
                                    "Could not change your profile picture: {error}",
                                )
                                .replace("{error}", &error.to_string()),
                            ));
                        }
                    }
                    waker.wake();
                });
            }
            Command::SetGroupName { chat, name } => self.set_group_name(chat, name),
            Command::SetGroupDescription { chat, description } => {
                self.set_group_description(chat, description);
            }
            Command::GroupInviteLink { chat, reset } => self.group_invite_link(chat, reset),
            Command::AddGroupMembers { chat, members } => self.add_group_members(chat, members),
            Command::SetGroupPermission {
                chat,
                permission,
                members,
            } => self.set_group_permission(chat, permission, members),
            Command::ChangeGroupMember {
                chat,
                member,
                change,
            } => self.change_group_member(chat, member, change),
            Command::GroupManaged { chat, answer } => self.group_managed(chat, answer),
            Command::PickGroupPicture(chat) => {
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
            Command::SetGroupPicture { chat, jpeg } => self.set_group_picture(chat, jpeg),
            Command::PickNewGroupPicture => self.pick_new_group_picture(),
            Command::CreateGroup {
                request,
                subject,
                members,
                picture,
            } => self.create_group(request, subject, members, picture),
            Command::GroupCreated {
                request,
                result,
                picture,
            } => self.group_created(request, result, picture),
            Command::GroupEdited {
                chat,
                edit,
                session,
                result,
            } => {
                // A completion from a departed session belongs to the account
                // that left; it must not clear the next one's state.
                if session == self.account_session {
                    self.group_edited(chat, edit, result);
                }
            }
            Command::SetDisappearingTimer { chat, seconds } => {
                self.set_disappearing_timer(chat, seconds)
            }
            Command::TimerSet {
                chat,
                session,
                seconds,
                result,
            } => self.timer_set(chat, session, seconds, result),
            Command::ProfileSaved {
                name,
                about,
                picture,
            } => {
                if let Some(name) = name {
                    let _ = self.archive.set_meta("me_name", &name);
                    self.me_name = Some(name);
                }
                if let Some(about) = about {
                    let _ = self.archive.set_meta("me_about", &about);
                    self.me_about = Some(about).filter(|about| !about.is_empty());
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
            Command::PickNotificationSound { mention, root } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Choose a notification sound"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Audio"),
                            &["wav", "mp3", "ogg", "oga"],
                        )
                        .pick_file()
                    {
                        let result = crate::sounds::import(&path, &root);
                        let _ = events.send(Event::NotificationSoundPicked { mention, result });
                        waker.wake();
                    }
                });
            }
            Command::AdoptSound {
                mention,
                from,
                root,
            } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || match crate::sounds::import(&from, &root) {
                    Ok(to) => {
                        let _ = events.send(Event::SoundAdopted { mention, from, to });
                        waker.wake();
                    }
                    Err(error) => log::warn!("could not copy a notification sound: {error}"),
                });
            }
            Command::AdoptChatSounds => {
                let sounds = crate::sounds::external_chat_sounds(&self.archive, &self.dirs.state);
                if !sounds.is_empty() {
                    let root = crate::sounds::chat_root(&self.dirs.state);
                    let commands = self.commands.clone();
                    tokio::task::spawn_blocking(move || {
                        let copied = sounds
                            .into_iter()
                            .filter_map(|(chat, from)| match crate::sounds::import(&from, &root) {
                                Ok(to) => Some((chat, from, to)),
                                Err(error) => {
                                    log::warn!(
                                        "could not copy a chat's notification sound: {error}"
                                    );
                                    None
                                }
                            })
                            .collect();
                        let _ = commands.send(Command::ChatSoundsAdopted(copied));
                    });
                }
            }
            Command::ChatSoundsAdopted(copied) => {
                // A chat merged under its phone number while its sound was
                // copied takes the copy there, if it still names the file.
                let copied = copied
                    .into_iter()
                    .map(|(chat, from, to)| (self.canonical_str(&chat), from, to))
                    .collect();
                for chat in crate::sounds::apply_adopted(&self.archive, copied) {
                    self.emit_chat(&chat);
                }
            }
            Command::SaveAttachmentAs { source, name } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;
                let save_dir = shared_save_dir();

                tokio::task::spawn_blocking(move || {
                    let mut dialog = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Save attachment"))
                        .set_file_name(&name);
                    if let Some(start) = save_dialog_dir(remembered_save_dir(&save_dir)) {
                        dialog = dialog.set_directory(start);
                    }
                    // Cancelling the dialog saves nothing and says nothing.
                    let Some(target) = dialog.save_file() else {
                        return;
                    };
                    if let Some(parent) = target.parent() {
                        note_save_dir(&save_dir, parent);
                    }
                    let event = match copy_unless_same_file(&source, &target) {
                        Ok(()) => Event::Info(
                            crate::i18n::gettext(locale, "Saved {}").replacen(
                                "{}",
                                &target
                                    .file_name()
                                    .map_or_else(
                                        || name.clone(),
                                        |name| name.to_string_lossy().into_owned(),
                                    )
                                    .to_string(),
                                1,
                            ),
                        ),
                        Err(error) => Event::Error(
                            crate::i18n::gettext(locale, "Could not save the attachment: {error}")
                                .replace("{error}", &error.to_string()),
                        ),
                    };
                    let _ = events.send(event);
                    waker.wake();
                });
            }
            Command::AttachmentMissing {
                chat,
                message,
                card,
                path,
            } => self.attachment_missing(&chat, &message, card, &path),
            Command::ShowFileInFolder {
                chat,
                message,
                path,
            } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let commands = self.commands.clone();
                let locale = self.locale;
                tokio::task::spawn_blocking(move || match crate::opener::show_in_folder(&path) {
                    Ok(()) => {}
                    Err(crate::opener::RevealError::Missing) => {
                        let _ = commands.send(Command::AttachmentMissing {
                            chat,
                            message,
                            card: None,
                            path,
                        });
                        let _ = events.send(Event::Error(
                            crate::i18n::gettext(
                                locale,
                                "This file is no longer on this computer. Download it again.",
                            )
                            .into_owned(),
                        ));
                        waker.wake();
                    }
                    Err(crate::opener::RevealError::Other(error)) => {
                        let _ = events.send(Event::Error(error));
                        waker.wake();
                    }
                });
            }
            Command::OpenLog(path) => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = crate::opener::open_or_reveal(locale, &path) {
                        let _ = events.send(Event::Error(error));
                        waker.wake();
                    }
                });
            }
            Command::SaveAttachments { files } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;
                let save_dir = shared_save_dir();

                tokio::task::spawn_blocking(move || {
                    let mut dialog = rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Save album"));
                    if let Some(start) = save_dialog_dir(remembered_save_dir(&save_dir)) {
                        dialog = dialog.set_directory(start);
                    }
                    let Some(folder) = dialog.pick_folder() else {
                        return;
                    };
                    note_save_dir(&save_dir, &folder);
                    let mut saved = 0usize;
                    let mut failed = Vec::new();
                    for (source, name) in files {
                        match save_album_copy(&source, &folder, &name) {
                            Ok(_) => saved += 1,
                            Err(error) => failed.push(format!("{name}: {error}")),
                        }
                    }
                    let saved_words =
                        crate::i18n::gettext(locale, "Saved {saved} album attachments")
                            .replace("{saved}", &saved.to_string());
                    let event = if failed.is_empty() {
                        Event::Info(saved_words)
                    } else {
                        Event::Error(crate::i18n::fill(
                            &crate::i18n::gettext(
                                locale,
                                "{saved} saved; {failed} could not be saved: {names}",
                            ),
                            &[
                                ("saved", &saved.to_string()),
                                ("failed", &failed.len().to_string()),
                                ("names", &failed.join("; ")),
                            ],
                        ))
                    };
                    let _ = events.send(event);
                    waker.wake();
                });
            }
            Command::PrepareClipboardImage(path) => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || {
                    let result = image::open(&path)
                        .map_err(|error| error.to_string())
                        .map(|img| {
                            let rgba = img.to_rgba8();
                            let (width, height) = rgba.dimensions();
                            crate::model::DecodedImage {
                                width: width as usize,
                                height: height as usize,
                                bytes: rgba.into_raw(),
                            }
                        });
                    let _ = events.send(Event::ClipboardImage(result));
                    waker.wake();
                });
            }
            Command::PickStickerPicture => {
                let commands = self.commands.clone();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let result = match rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Make a sticker"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Pictures"),
                            &["png", "jpg", "jpeg", "webp", "gif"],
                        )
                        .pick_file()
                    {
                        Some(path) => std::fs::read(&path)
                            .map_err(|error| error.to_string())
                            .and_then(|bytes| super::super::sticker_maker::inspect(&bytes))
                            .map(|(width, height, transparent)| (path, width, height, transparent)),
                        // Ignore file-picker cancellation.
                        None => Err(String::new()),
                    };
                    let _ = commands.send(Command::StickerPicturePicked { result });
                });
            }
            Command::StickerPicturePicked { result } => match result {
                Ok((path, width, height, transparent)) => self.emit(Event::StickerPicture {
                    path,
                    width,
                    height,
                    transparent,
                }),
                Err(error) if error.is_empty() => {}
                Err(error) => self.emit(Event::Error(sticker_failure(self.locale, &error))),
            },
            Command::MakeSticker {
                source,
                crop,
                transparent,
                emojis,
                chat,
                quoting,
            } => {
                let commands = self.commands.clone();
                let dir = self.dirs.sticker_cache_dir().join("made");
                tokio::task::spawn_blocking(move || {
                    let result = std::fs::read(&source)
                        .map_err(|error| error.to_string())
                        .and_then(|bytes| {
                            super::super::sticker_maker::make(&bytes, crop, transparent, &emojis)
                        })
                        .and_then(|sticker| {
                            std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                            let hash = super::super::sticker_store::content_hash(&sticker);
                            let path = dir.join(format!("{hash}.webp"));
                            std::fs::write(&path, sticker).map_err(|error| error.to_string())?;
                            Ok(path)
                        });
                    let _ = commands.send(Command::StickerMade {
                        result,
                        chat,
                        quoting,
                    });
                });
            }
            Command::StickerMade {
                result,
                chat,
                quoting,
            } => match (result, chat) {
                (Ok(path), Some(chat)) => self.send_sticker(chat, path, quoting),
                (Ok(path), None) => {
                    self.favorite_sticker(&path);
                    self.emit(Event::Info(
                        crate::i18n::gettext(self.locale, "Added to favorites").into_owned(),
                    ));
                }
                (Err(error), _) => self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not make the sticker: {error}")
                        .replace("{error}", &sticker_failure(self.locale, &error)),
                )),
            },
            Command::PreparePicturePreview {
                target,
                width,
                height,
                rgba,
            } => {
                let commands = self.commands.clone();
                tokio::task::spawn_blocking(move || {
                    let image = super::super::picture_edit::preview(width, height, &rgba);
                    let _ = commands.send(Command::PicturePreviewReady { target, image });
                });
            }
            Command::PicturePreviewReady { target, image } => {
                self.emit(Event::PicturePreviewReady { target, image });
            }
            Command::InspectPicture { target, path } => {
                let commands = self.commands.clone();
                tokio::task::spawn_blocking(move || {
                    let result = std::fs::read(&path)
                        .map_err(|error| error.to_string())
                        .and_then(super::super::picture_edit::inspect);
                    let _ = commands.send(Command::PictureInspected { target, result });
                });
            }
            Command::PictureInspected { target, result } => {
                let result = result.map_err(|error| sticker_failure(self.locale, &error));
                self.emit(Event::PictureInspected { target, result });
            }
            Command::SamplePicture { target, origin } => {
                let commands = self.commands.clone();
                tokio::task::spawn_blocking(move || {
                    let result = super::super::picture_edit::sample(&origin);
                    let _ = commands.send(Command::PictureSampled { target, result });
                });
            }
            Command::PictureSampled { target, result } => {
                self.emit(Event::PictureSampled { target, result });
            }
            Command::ApplyPictureEdit { target, origin } => {
                let commands = self.commands.clone();
                let dir = self.dirs.media_cache_dir().join("edited");
                tokio::task::spawn_blocking(move || {
                    let result = super::super::picture_edit::write(&origin, &dir);
                    let _ = commands.send(Command::PictureEdited { target, result });
                });
            }
            Command::PictureEdited { target, result } => {
                let result = result.map_err(|error| sticker_failure(self.locale, &error));
                self.emit(Event::PictureEdited { target, result });
            }
            Command::PickStickerArchive => {
                let commands = self.commands.clone();
                let packs = self.packs_dir();
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let result = match rfd::FileDialog::new()
                        .set_title(crate::i18n::gettext(locale, "Add a sticker pack"))
                        .add_filter(
                            crate::i18n::gettext(locale, "Sticker packs"),
                            &["wastickers", "zip"],
                        )
                        .pick_file()
                    {
                        Some(path) => super::super::sticker_import::import_archive(&path, &packs),
                        // Ignore file-picker cancellation.
                        None => Err(String::new()),
                    };
                    let _ = commands.send(Command::StickerPackImported { result });
                });
            }
            Command::SaveContact {
                id,
                full_name,
                first_name,
                to_phone,
            } => {
                self.save_contact(id, full_name, first_name, to_phone);
            }
            Command::ContactSaved {
                generation,
                id,
                name,
                first_name,
                error,
            } => {
                if generation != self.contact_generation {
                    return;
                }
                if let Some(error) = error {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Could not save contact: {error}")
                            .replace("{error}", &error.to_string()),
                    ));
                    return;
                }
                let contact = Contact {
                    id: id.clone(),
                    full_name: Some(name.clone()),
                    first_name: first_name.filter(|first| !first.is_empty()),
                    push_name: None,
                    // Saved here, through the phone's address book.
                    saved: true,
                };
                if let Err(error) = self.archive.upsert_contact(&contact) {
                    log::warn!("could not store the contact: {error}");
                }
                // Preserve the stored push name during contact updates.
                let stored = self.archive.contact(&id).ok().flatten().unwrap_or(contact);
                // Status audiences read the cache, so it learns the contact
                // is saved now.
                self.contacts.insert(id.clone(), stored.clone());
                self.emit(Event::Contacts(vec![stored]));
                self.emit(Event::Info(
                    crate::i18n::gettext(self.locale, "Added {name} to contacts")
                        .replace("{name}", &name.to_string()),
                ));
                self.emit_chat(&id);
            }
            Command::NewContact {
                request,
                phone,
                full_name,
                first_name,
                to_phone,
            } => {
                let Some(phone) = crate::util::international_phone(&phone) else {
                    self.emit(Event::ContactFailed {
                        request,
                        error: "Enter a valid international phone number".to_owned(),
                    });
                    return;
                };
                let Some(client) = self.client.clone() else {
                    self.emit(Event::ContactFailed {
                        request,
                        error: "Not connected to WhatsApp".to_owned(),
                    });
                    return;
                };
                let commands = self.commands.clone();
                let jid = Jid::pn(&phone);
                let generation = self.contact_generation;
                tokio::spawn(async move {
                    // Use WhatsApp's registration check before opening the chat, and open it
                    // under the number the check answers with, which need not be the one typed.
                    let registered = client
                        .contacts()
                        .is_on_whatsapp(&[jid])
                        .await
                        .map(|results| {
                            results
                                .iter()
                                .find(|result| result.is_registered)
                                .map(|result| {
                                    registered_number(&phone, &result.jid, result.pn_jid.as_ref())
                                })
                        })
                        .map_err(|_| "Could not check the number. Please try again.".to_owned());
                    let _ = commands.send(Command::ContactChecked {
                        generation,
                        request,
                        phone,
                        full_name,
                        first_name,
                        to_phone,
                        registered,
                    });
                });
            }
            Command::ContactChecked {
                generation,
                request,
                phone,
                full_name,
                first_name,
                to_phone,
                registered,
            } => {
                if generation != self.contact_generation {
                    return;
                }
                let number = match registered {
                    Ok(Some(number)) => number,
                    Ok(None) => {
                        self.emit(Event::ContactFailed {
                            request,
                            error: "This number is not on WhatsApp".to_owned(),
                        });
                        return;
                    }
                    Err(error) => {
                        self.emit(Event::ContactFailed { request, error });
                        return;
                    }
                };
                if number != phone {
                    log::info!("the number typed is registered on WhatsApp in another form");
                }
                let id = format!("{number}@s.whatsapp.net");
                if let Some(full_name) = full_name.clone() {
                    self.save_contact(id.clone(), full_name, first_name, to_phone);
                }
                self.emit(Event::ContactReady {
                    request,
                    id,
                    name: full_name,
                });
            }
            Command::StickerPackImported { result } => match result {
                Ok(name) => {
                    self.emit_stickers();
                    self.emit(Event::Info(
                        crate::i18n::gettext(self.locale, "Added sticker pack \"{name}\"")
                            .replace("{name}", &name.to_string()),
                    ));
                }
                Err(error) if error.is_empty() => self.emit_stickers(),
                Err(error) => self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not add sticker pack: {error}")
                        .replace("{error}", &sticker_failure(self.locale, &error)),
                )),
            },
            Command::DeleteStickerPack { dir } => {
                let root = self.packs_dir();
                if dir.starts_with(&root) && dir != root && std::fs::remove_dir_all(&dir).is_ok() {
                    self.emit_stickers();
                }
            }
            Command::SendVoice {
                chat,
                samples,
                quoting,
            } => self.send_voice(chat, samples, quoting),
            Command::MarkPlayed {
                chat,
                message,
                sender,
                receipts,
            } => {
                self.store_played(&chat, &message);
                if receipts {
                    self.mark_played(chat, message, sender);
                }
            }
            Command::SendGif { chat, gif, quoting } => self.send_gif(chat, gif, quoting),
            Command::SearchGifs {
                query,
                key,
                offset,
                request,
            } => {
                let commands = self.commands.clone();
                let dir = self.dirs.cache.join("gifs");
                let locale = self.locale;

                tokio::task::spawn_blocking(move || {
                    let results = search_gifs(locale, &query, &key, &dir, offset);
                    let _ = commands.send(Command::GifResults {
                        query,
                        offset,
                        request,
                        results,
                    });
                });
            }
            Command::FetchGifAnimation { id, url, extension } => {
                let commands = self.commands.clone();
                let dir = self.dirs.cache.join("gifs");
                tokio::task::spawn_blocking(move || {
                    let _ = std::fs::create_dir_all(&dir);
                    let path = gif_path(&dir, &id, &extension);
                    let path = if path.exists() {
                        Some(path)
                    } else {
                        fetch_gif(&url, &path)
                    };
                    let _ = commands.send(Command::GifAnimated { id, path });
                });
            }
            Command::ReceiptsPrivacy { disabled } => {
                self.emit(Event::ReceiptsPrivacy { disabled });
            }
            Command::AccountPrivacy { values, failed } => {
                self.emit(Event::AccountPrivacy { values, failed });
            }
            Command::FetchAccountPrivacy => {
                if let Some(client) = self.client.clone() {
                    let commands = self.commands.clone();
                    tokio::spawn(async move {
                        publish_account_privacy(&client, &commands).await;
                    });
                }
            }
            Command::SetAccountPrivacy { kind, choice } => self.set_account_privacy(kind, choice),
            Command::AccountPrivacySaved { kind } => {
                self.emit(Event::AccountPrivacySaved { kind });
            }
            Command::AccountPrivacyFailed { kind } => {
                self.emit(Event::AccountPrivacyFailed { kind });
                self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not update privacy settings.")
                        .into_owned(),
                ));
            }
            Command::SetOnline(online) => self.set_online(online),
            // Only meaningful while the archive cannot be opened.
            Command::StartOverArchive => {}
            Command::PreviewInvite(target) => {
                let code = match &target {
                    crate::model::InviteTarget::Link(code) => code.clone(),
                    crate::model::InviteTarget::Message { chat, id } => {
                        let result = self
                            .message_invitation(chat, id)
                            .map(|invite| invite.info(self.locale));
                        self.emit(Event::InvitePreview { target, result });
                        return;
                    }
                };
                let Some(client) = self.client.clone() else {
                    self.emit(Event::InvitePreview {
                        target,
                        result: Err(crate::i18n::gettext(
                            self.locale,
                            "CosmicZap is not connected to WhatsApp",
                        )
                        .into_owned()),
                    });
                    return;
                };
                let events = self.events.clone();
                let waker = self.waker.clone();
                let locale = self.locale;
                tokio::spawn(async move {
                    let result = client
                        .groups()
                        .get_invite_info(&code)
                        .await
                        .map(|group| crate::model::InviteInfo {
                            id: group.id.to_string(),
                            subject: group.subject.unwrap_or_default(),
                            description: group.description.filter(|text| !text.trim().is_empty()),
                            members: Some(
                                group
                                    .participant_count
                                    .map_or(group.participants.len(), |size| size as usize),
                            ),
                            approval: group.membership_approval,
                        })
                        .map_err(|error| invite_error(locale, &error.to_string()));
                    let _ = events.send(Event::InvitePreview { target, result });
                    waker.wake();
                });
            }
            Command::JoinInvite(target) => {
                let Some(client) = self.client.clone() else {
                    self.emit(Event::InviteJoined {
                        target,
                        result: Err(crate::i18n::gettext(
                            self.locale,
                            "CosmicZap is not connected to WhatsApp",
                        )
                        .into_owned()),
                    });
                    return;
                };
                let request = match &target {
                    crate::model::InviteTarget::Link(code) => {
                        group_invites::Join::Link(code.clone())
                    }
                    crate::model::InviteTarget::Message { chat, id } => {
                        match self.message_invitation(chat, id) {
                            Ok(invite) => group_invites::Join::Private(invite),
                            Err(error) => {
                                self.emit(Event::InviteJoined {
                                    target,
                                    result: Err(error),
                                });
                                return;
                            }
                        }
                    }
                };
                let commands = self.commands.clone();
                let locale = self.locale;
                let session = self.account_session;
                tokio::spawn(async move {
                    use whatsapp_rust::JoinGroupResult;
                    let groups = client.groups();
                    let joined = match request {
                        group_invites::Join::Link(code) => {
                            groups.join_with_invite_code(&code).await
                        }
                        group_invites::Join::Private(invite) => {
                            groups
                                .join_with_invite_v4(
                                    invite.group,
                                    &invite.code,
                                    invite.expiration,
                                    invite.admin,
                                )
                                .await
                        }
                    };
                    let result = match joined {
                        Ok(JoinGroupResult::Joined(jid)) => Ok((jid.to_string(), false)),
                        Ok(JoinGroupResult::PendingApproval(jid)) => Ok((jid.to_string(), true)),
                        Err(error) => Err(invite_error(locale, &error.to_string())),
                    };
                    let _ = commands.send(Command::InviteJoined {
                        session,
                        target,
                        result,
                    });
                });
            }
            Command::InviteJoined {
                session,
                target,
                result,
            } => {
                if session != self.account_session {
                    return;
                }
                let result = result.map(|(id, pending)| {
                    if !pending {
                        self.ensure_chat(&id, None);
                        self.request_group_info(&id, true);
                        self.emit_chat(&id);
                    }
                    (id, pending)
                });
                self.emit(Event::InviteJoined { target, result });
            }
            Command::InspectUpdate => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::updates::updater()
                        .map_err(|error| format!("{error:#}"))
                        .and_then(|updater| {
                            if !crate::updates::SIGNED {
                                return Err("Releases are not signed yet; install the new version from its release page".to_owned());
                            }
                            updater.installation().map_err(|reason| reason.to_string())
                        });
                    let _ = events.send(Event::UpdateSupport(result));
                    waker.wake();
                });
            }
            Command::DownloadUpdate { release, source } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::updates::updater()
                        .and_then(|updater| {
                            updater
                                .with_source(source)
                                .download(&release, |received, total| {
                                    let _ = events.send(Event::UpdateProgress { received, total });
                                    waker.wake();
                                })
                        })
                        .map(Box::new)
                        .map_err(|error| format!("{error:#}"));
                    let _ = events.send(Event::UpdateDownloaded(result));
                    waker.wake();
                });
            }
            Command::InstallUpdate {
                prepared,
                arguments,
            } => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || {
                    let result = crate::updates::updater()
                        .and_then(|updater| updater.handoff(*prepared, arguments))
                        .map_err(|error| format!("{error:#}"));
                    let _ = events.send(Event::UpdateInstalling(result));
                    waker.wake();
                });
            }
            Command::CheckForUpdates => {
                let events = self.events.clone();
                let waker = self.waker.clone();
                tokio::task::spawn_blocking(move || {
                    match crate::updates::updater().and_then(|updater| updater.check()) {
                        Ok(Some(release)) => {
                            let _ = events.send(Event::UpdateAvailable {
                                version: release.version,
                                url: release.url,
                            });
                            waker.wake();
                        }
                        Ok(None) => log::debug!("this is the newest release"),
                        Err(error) => {
                            log::debug!("could not check for a newer release: {error:#}")
                        }
                    }
                });
            }
            Command::GifResults {
                query,
                offset,
                request,
                results,
            } => {
                self.emit(Event::Gifs {
                    query,
                    offset,
                    request,
                    results,
                });
            }
            Command::GifAnimated { id, path } => {
                self.emit(Event::GifAnimated { id, path });
            }
            Command::ViewStickerPack { chat, message } => self.view_sticker_pack(&chat, &message),
            Command::StickerPackViewed { result } => {
                let result = result.map_err(|error| sticker_failure(self.locale, &error));
                self.emit(Event::StickerPackPreview(result));
            }
            Command::AddStickerPack { dir, name } => self.add_sticker_pack(&dir, &name),
            Command::SendStickerPack { chat, dir } => self.send_sticker_pack(chat, dir),
            Command::CreateStickerPack { name } => {
                match super::super::sticker_store::create_local_pack(
                    &self.packs_dir(),
                    &name,
                    crate::util::now(),
                ) {
                    Ok(_) => self.emit_stickers(),
                    Err(error) => self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Could not create the pack: {error}")
                            .replace("{error}", &sticker_failure(self.locale, &error)),
                    )),
                }
            }
            Command::SetStickerPack {
                pack,
                sticker,
                member,
            } => {
                // Restrict changes to folders in the pack directory.
                let root = self.packs_dir();
                if pack.starts_with(&root) && pack != root {
                    if let Err(error) =
                        super::super::sticker_store::set_member(&pack, &sticker, member)
                    {
                        log::warn!("could not file a sticker in its pack: {error}");
                    }
                    self.emit_stickers();
                }
            }
            Command::RecentStickers => {
                self.fetch_missing_stickers();
                self.emit_stickers();
            }
            Command::StickerFetched { hash, result } => {
                self.sticker_fetches.remove(&hash);
                match &result {
                    Ok(path) => {
                        if self.archive.set_sticker_path(&hash, path).is_err() {
                            log::warn!("could not file a sticker");
                        }
                    }
                    Err(error) if sticker_pace::rate_limited(error) => {
                        log::warn!("sticker downloads paused: the server asked to slow down");
                        self.sticker_pace.limited(Instant::now());
                        self.sticker_resume = true;
                    }
                    Err(_error) => {
                        log::warn!("could not fetch a sticker");
                        self.sticker_failed.insert(hash);
                    }
                }
                let arrived = result.is_ok();
                // The next missing ones take the freed places.
                self.fetch_missing_stickers();
                self.picker_sticker_settled(arrived);
            }
            Command::MeInfo { about } => {
                self.me_about = about;
                match &self.me_about {
                    Some(about) => {
                        let _ = self.archive.set_meta("me_about", about);
                    }
                    None => {
                        let _ = self.archive.set_meta("me_about", "");
                    }
                }
                self.emit(self.me_event());
            }
            Command::React {
                chat,
                message,
                emoji,
            } => self.react(chat, message, emoji),
            Command::LeaveGroup { chat, archive } => {
                self.leave_group(chat, archive).await;
            }
            Command::SetArchived(chat, archived) => {
                self.archive_on_phone(&chat, archived);
            }
            Command::Archived {
                chat,
                archived,
                at,
                request,
                result,
            } => self.archived(chat, archived, at, request, result),
            Command::DeleteChat(chat) => {
                // The phone deletes first. Deleting here while offline would
                // leave the chat on the phone, and the next sync would bring
                // it back despite the dialog saying it was deleted there too.
                let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Connect to WhatsApp to delete this chat",
                        )
                        .into_owned(),
                    ));
                    return;
                };
                let through = clear_boundary(self.archive.messages(&chat, None, 1))
                    .unwrap_or_else(crate::util::now);
                let commands = self.commands.clone();
                tokio::spawn(async move {
                    let deleted = client
                        .chat_actions()
                        .delete_chat(
                            &jid,
                            true,
                            Some(whatsapp_rust::message_range(through, None, Vec::new())),
                        )
                        .await
                        .is_ok();
                    let _ = commands.send(Command::ChatDeleted {
                        chat,
                        deleted,
                        through,
                    });
                });
            }
            Command::ChatDeleted {
                chat,
                deleted,
                through,
            } => {
                if deleted {
                    self.remove_chat(&chat, through, true);
                } else {
                    log::warn!("the phone did not delete a chat");
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "The phone did not delete this chat. Try again when connected",
                        )
                        .into_owned(),
                    ));
                }
            }
            Command::ClearChat(chat) => {
                // The phone clears first, for the same reason it deletes
                // first: clearing here while offline would leave the messages
                // on the phone, and the next sync would bring them back
                // despite the dialog saying they were cleared there too.
                let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Connect to WhatsApp to clear this chat")
                            .into_owned(),
                    ));
                    return;
                };
                let Some(through) = clear_boundary(self.archive.messages(&chat, None, 1)) else {
                    // Without the boundary this archive would be cleared through
                    // a time it never agreed to, and the two sides would drift
                    // while the dialog said they matched. Nothing is cleared
                    // anywhere.
                    log::warn!("could not read the boundary of a chat to clear");
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Could not read this chat's messages. Try again",
                        )
                        .into_owned(),
                    ));
                    return;
                };
                let commands = self.commands.clone();
                tokio::spawn(async move {
                    let cleared = client
                        .chat_actions()
                        .clear_chat_with_options(
                            &jid,
                            whatsapp_rust::ClearChatOptions::default()
                                .with_starred_messages(whatsapp_rust::StarredMessages::Keep)
                                .with_media(whatsapp_rust::MediaDeletion::Delete),
                            Some(whatsapp_rust::message_range(through, None, Vec::new())),
                        )
                        .await
                        .is_ok();
                    let _ = commands.send(Command::ChatCleared {
                        chat,
                        cleared,
                        through,
                    });
                });
            }
            Command::ChatCleared {
                chat,
                cleared,
                through,
            } => {
                if cleared {
                    if !self.empty_chat(&chat, through, true, false) {
                        // The phone has cleared it; say so rather than leave
                        // the messages here looking as if nothing happened.
                        self.emit(Event::Error(
                            crate::i18n::gettext(
                                self.locale,
                                "The phone cleared this chat, but CosmicZap could not clear it here",
                            )
                            .into_owned(),
                        ));
                    }
                } else {
                    log::warn!("the phone did not clear a chat");
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "The phone did not clear this chat. Try again when connected",
                        )
                        .into_owned(),
                    ));
                }
            }
            Command::SetPinned(chat, pinned) => {
                let _ = self.archive.set_pinned(&chat, pinned);
                self.emit_chat(&chat);
                self.tell_phone(&chat, move |client, jid| async move {
                    if pinned {
                        client.chat_actions().pin_chat(&jid).await
                    } else {
                        client.chat_actions().unpin_chat(&jid).await
                    }
                    .map_err(|error| error.to_string())
                });
            }
            Command::SetMessagePinned {
                chat,
                message,
                duration,
            } => self.set_pin(chat, message, duration),
            Command::MessagePinned {
                chat,
                message,
                duration,
                at,
                generation,
                session,
                expires_at,
                result,
            } => {
                if self.star_session != session
                    || self
                        .pin_generation
                        .get(&(chat.clone(), message.clone()))
                        .copied()
                        != Some(generation)
                {
                    return;
                }
                if let Err(error) = &result {
                    self.emit(Event::Error(error.clone()));
                } else {
                    let written = if duration.is_some() {
                        self.archive.pin(&chat, &message, at, expires_at)
                    } else {
                        self.archive.unpin(&chat, &message, at)
                    };
                    match written {
                        Ok(true) => {
                            self.emit(Event::PinChanged {
                                chat: chat.clone(),
                                message,
                                duration,
                            });
                            self.emit_pins(&chat);
                        }
                        Ok(false) => {}
                        Err(error) => self.emit(Event::Error(error.to_string())),
                    }
                }
            }
            Command::ChannelMutes(mutes) => {
                for (chat, muted) in mutes {
                    let Ok(Some(known)) = self.archive.chat(&chat) else {
                        continue;
                    };
                    // Mirror the phone's channel Mute without echoing it back.
                    if muted != known.muted(crate::util::now()) {
                        let _ = self.archive.set_muted(&chat, muted.then_some(0));
                        self.emit_chat(&chat);
                    }
                }
            }
            Command::ChannelNames { generation, names } => {
                if generation != self.channel_list_generation {
                    return;
                }
                self.drop_unfollowed_empty_channels(&names);
                for (chat, name) in names {
                    if name.trim().is_empty() {
                        continue;
                    }
                    let Ok(Some(known)) = self.archive.chat(&chat) else {
                        continue;
                    };
                    if name != known.name {
                        let _ = self.archive.rename_chat(&chat, &name);
                        self.emit_chat(&chat);
                    }
                }
            }
            Command::ChannelPictures(list) => self.channel_pictures_listed(list),
            Command::SetFavorite(chat, favorite) => self.set_favorite_chat(&chat, favorite),
            Command::FavoritesSent {
                through,
                at,
                success,
            } => self.favorites_sent(through, at, success),
            Command::SetMuted(chat, until) => {
                let _ = self.archive.set_muted(&chat, until);
                self.emit_chat(&chat);
                let channel = chat.ends_with("@newsletter");
                self.tell_phone(&chat, move |client, jid| async move {
                    // A channel also keeps its own mute on the server, which
                    // WhatsApp Web toggles as the channel's Mute.
                    if channel
                        && let Err(error) = client
                            .newsletter()
                            .set_admin_mute(&jid, until.is_some())
                            .await
                    {
                        log::debug!("channel mute not sent: {error}");
                    }
                    match until {
                        None => client.chat_actions().unmute_chat(&jid).await,
                        Some(0) => client.chat_actions().mute_chat(&jid).await,
                        Some(seconds) => {
                            client
                                .chat_actions()
                                .mute_chat_until(&jid, seconds * 1000)
                                .await
                        }
                    }
                    .map_err(|error| error.to_string())
                });
            }
            Command::CreateLabel { name, color_hex } => self.create_label(name, color_hex),
            Command::UpdateLabel {
                id,
                name,
                color_hex,
            } => match self.archive.update_label(&id, &name, &color_hex) {
                Ok(true) => self.emit_labels(),
                Ok(false) => log::info!("label not updated: gone, empty, or taken"),
                Err(error) => log::warn!("could not update label: {error}"),
            },
            Command::DeleteLabel(id) => match self.archive.delete_label(&id) {
                Ok(true) => self.emit_labels(),
                Ok(false) => {}
                Err(error) => log::warn!("could not delete label: {error}"),
            },
            Command::SetChatLabels { chat, labels } => {
                if let Err(error) = self.archive.set_chat_labels(&chat, &labels) {
                    log::warn!("could not assign labels: {error}");
                }
                self.emit_chat(&chat);
            }
            Command::SetLocked(chat, locked) => {
                let _ = self.archive.set_locked(&chat, locked);
                self.emit_chat(&chat);
                self.tell_phone(&chat, move |client, jid| async move {
                    if locked {
                        client.chat_actions().lock_chat(&jid).await
                    } else {
                        client.chat_actions().unlock_chat(&jid).await
                    }
                    .map_err(|error| error.to_string())
                });
            }
            Command::PairWithPhone(phone) => {
                let Some(client) = self.client.clone() else {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Not connected to WhatsApp yet")
                            .into_owned(),
                    ));
                    return;
                };
                self.pairing_phone = Some(phone.clone());
                self.pair_code = None;
                let status = self.unlinked();
                self.set_status(status);
                let commands = self.commands.clone();
                tokio::spawn(async move {
                    let result = client
                        .pair_with_code(PairCodeOptions {
                            phone_number: phone,
                            ..Default::default()
                        })
                        .await
                        .map_err(|error| error.to_string());
                    let _ = commands.send(Command::PairCode { result });
                });
            }
            Command::PairCode { result } => match result {
                Ok(code) => {
                    self.pair_code = Some(code);
                    let status = self.unlinked();
                    self.set_status(status);
                }
                Err(error) => {
                    self.pairing_phone = None;
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Could not link by phone number: {error}",
                        )
                        .replace("{error}", &error.to_string()),
                    ));
                    let status = self.unlinked();
                    self.set_status(status);
                }
            },
            Command::Unlink => {
                let answered = if let Some(client) = self.client.clone() {
                    // The logged-out event clears this side either way; a
                    // phone that never confirmed may still list the device.
                    // A link that does not answer must not hold the worker.
                    match tokio::time::timeout(Duration::from_secs(15), client.logout()).await {
                        Ok(report) => {
                            if let whatsapp_rust::DeregistrationOutcome::Failed { source } =
                                &report.deregistration
                            {
                                log::warn!("the phone did not confirm the unlink: {source}");
                            }
                            true
                        }
                        Err(_) => {
                            log::warn!("unlinking timed out; clearing this side");
                            false
                        }
                    }
                } else {
                    false
                };
                // The client is dropped by now, so its session can be deleted.
                if !answered {
                    self.on_logged_out().await;
                }
            }
            Command::RemoveAccount => {
                // A link that does not answer must not keep the account:
                // the folders go once the backend stops either way.
                if let Some(client) = self.client.clone()
                    && tokio::time::timeout(Duration::from_secs(15), client.logout())
                        .await
                        .is_err()
                {
                    log::warn!("unlinking a removed account timed out");
                }
                self.stop_bot().await;
                // Before the account goes, so its warning does not outlive it.
                self.retract_phone_silence();
                self.emit(Event::AccountRemoved);
            }
            Command::Reconnect => {
                if let Some(client) = self.client.clone() {
                    tokio::spawn(async move { client.reconnect_immediately().await });
                } else {
                    self.start_bot().await;
                }
            }
            Command::Relink => {
                self.stop_bot().await;
                self.start_bot().await;
            }
            Command::Shutdown => {}
            Command::OlderSent {
                chat,
                serial,
                request,
            } => self.older_sent(chat, serial, request),
            Command::OlderFailed {
                chat,
                serial,
                error,
            } => self.older_failed(chat, serial, error),
            Command::GroupInfoFailed {
                chat,
                permanent,
                request_generation,
            } => {
                if request_generation == self.group_info_generation.get(&chat).copied().unwrap_or(0)
                {
                    self.handle_failed_group(chat, permanent);
                }
            }
            Command::Sent { chat, id, error } => {
                let completed = self.interactive_sending.iter().find_map(
                    |((pending_chat, source), pending_id)| {
                        (pending_chat == &chat && pending_id == &id).then(|| source.clone())
                    },
                );
                if let Some(message) = completed {
                    self.interactive_sending
                        .remove(&(chat.clone(), message.clone()));
                    self.emit(Event::InteractiveReplyState {
                        chat: chat.clone(),
                        message,
                        pending: false,
                    });
                }
                if id.is_empty() {
                    // This is a command failure, not a failed message send.
                    if let Some(error) = error {
                        self.emit(Event::Error(failure_text(self.locale, &error)));
                    }
                    return;
                }
                // A row filed before its upload may have moved to the chat's
                // phone number since.
                let chat = self.canonical_str(&chat);
                let status = match &error {
                    Some(_) => Delivery::Failed,
                    None => Delivery::Sent,
                };
                if error.is_some() {
                    // A failed send is never acked; a retry stores the row again.
                    self.awaiting_ack.remove(&id);
                }
                let _ = self
                    .archive
                    .set_status(&chat, &id, status, crate::util::now());
                self.emit_message(&chat, &id);
                self.emit_chat(&chat);
                self.advance_serial_forward(&id);
                if let Some(error) = error {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Message not sent: {error}")
                            .replace("{error}", &failure_text(self.locale, &error)),
                    ));
                }
            }
            Command::Downloaded {
                card,
                chat,
                id,
                result,
            } => self.downloaded(chat, id, card, result),
            Command::DownloadMotion { chat, message } => self.download_motion(chat, message),
            Command::MotionDownloaded { chat, id, result } => {
                let result = result
                    .and_then(|path| {
                        let saved = self.archive.put_motion_path(&chat, &id, Some(&path));
                        self.record_download(path, saved)
                    })
                    .map_err(|error| failure_text(self.locale, &error));
                self.emit(Event::Motion {
                    chat,
                    message: id,
                    result,
                });
            }
            Command::AvatarFetched {
                id,
                full,
                path,
                changed,
            } => self.emit(Event::Avatar {
                id,
                full,
                path,
                changed,
            }),
            Command::AvatarFailed {
                id,
                full,
                force,
                attempt,
            } => self.avatar_failed(id, full, force, attempt),
            Command::LearnNumbers(numbers) => {
                for (lid, pn) in numbers {
                    self.learn_lid(&lid, &pn);
                }
            }
            Command::GroupRecipients {
                chat,
                id,
                recipients,
                lids,
                stored,
            } => {
                for (lid, pn) in lids {
                    self.learn_lid(&lid, &pn);
                }
                let saved = self.save_group_recipients(&chat, &id, &recipients);
                let _ = stored.send(saved);
            }
            Command::RefreshCommunities => self.refresh_communities(),
            Command::GroupCommunityMeta {
                chat,
                request_generation,
                parent_group_jid,
                is_parent_group,
                is_default_sub_group,
            } => {
                if request_generation != self.group_info_generation.get(&chat).copied().unwrap_or(0)
                {
                    return;
                }
                let _ = self.archive.set_group_community_meta(
                    &chat,
                    parent_group_jid.as_deref(),
                    is_parent_group,
                    is_default_sub_group,
                );
            }
            Command::CommunitiesLoaded {
                session,
                generation,
                communities,
            } => {
                if session != self.account_session
                    || generation != self.communities_refresh_generation
                {
                    return;
                }
                if let Err(error) = self.archive.save_communities(&communities) {
                    log::warn!("could not save communities: {error}");
                }
                self.emit_chats();
            }
            Command::CommunitiesRefreshFailed {
                session,
                generation,
                error,
            } => {
                if session != self.account_session
                    || generation != self.communities_refresh_generation
                {
                    return;
                }
                self.emit(Event::CommunitiesRefreshFailed(error));
            }
            Command::JoinCommunitySubgroup {
                community,
                subgroup,
            } => self.join_community_subgroup(community, subgroup),
            Command::JoinSubgroupResult {
                session,
                community,
                subgroup,
                result,
            } => {
                if session != self.account_session {
                    return;
                }
                match result {
                    Ok(()) => {
                        let name = self.archive.communities().ok().and_then(|list| {
                            list.into_iter().find(|c| c.id == community).and_then(|c| {
                                c.subgroups
                                    .into_iter()
                                    .find(|sg| sg.id == subgroup)
                                    .map(|sg| (sg.name, sg.is_default_sub_group))
                            })
                        });
                        let (label, is_default) = name.unwrap_or_else(|| (subgroup.clone(), false));
                        let _ = self.archive.ensure_chat(&subgroup, &label);
                        let _ = self.archive.set_group_community_meta(
                            &subgroup,
                            Some(&community),
                            false,
                            is_default,
                        );
                        self.group_info_requested.remove(&subgroup);
                        self.query_group_info(&subgroup);
                        self.emit_chats();
                        self.refresh_communities();
                        self.emit(Event::SubgroupJoined {
                            community,
                            subgroup,
                            error: None,
                        });
                    }
                    Err(error) => {
                        self.emit(Event::SubgroupJoined {
                            community,
                            subgroup,
                            error: Some(error),
                        });
                    }
                }
            }
            Command::GroupInfo {
                chat,
                name,
                description,
                description_generation,
                request_generation,
                participants,
                read_only,
                ephemeral_expiration,
                ephemeral_setting_timestamp,
                leave_generation,
                info_locked,
                admin,
                subject_generation,
                settings,
                settings_generation,
            } => {
                if request_generation != self.group_info_generation.get(&chat).copied().unwrap_or(0)
                {
                    return;
                }
                // A snapshot asked for before a rename made here was confirmed
                // may still carry the old subject: keep ours.
                let name = name.filter(|_| {
                    subject_generation >= self.subject_generation.get(&chat).copied().unwrap_or(0)
                });
                if name.as_deref().is_none_or(|name| name.trim().is_empty()) {
                    self.handle_failed_group(chat.clone(), false);
                } else {
                    self.group_info_tries.remove(&chat);
                    self.group_info_retry.retain(|(_, id)| id != &chat);
                }
                // A snapshot asked for before a permission or member change
                // made here was accepted may predate it: keep what we filed.
                let current = settings_generation
                    >= self.settings_generation.get(&chat).copied().unwrap_or(0);
                let participants = if current {
                    participants
                } else {
                    self.archive
                        .chat(&chat)
                        .ok()
                        .flatten()
                        .map(|row| row.participants)
                        .unwrap_or(participants)
                };
                let _ =
                    self.archive
                        .set_group_info(&chat, name.as_deref(), &participants, read_only);
                if current {
                    let _ = self.archive.set_group_rights(&chat, info_locked, admin);
                    let _ = self.archive.set_group_settings(&chat, &settings);
                }
                if description_generation
                    >= self.description_generation.get(&chat).copied().unwrap_or(0)
                {
                    let _ = self.archive.set_group_description(&chat, &description);
                }
                // Metadata that lists us again means we are back in, so a
                // remembered leave no longer holds. Only a snapshot asked for
                // after the leave counts: one already in flight when it was
                // confirmed still lists us and would undo it.
                if leave_generation >= self.leave_generation.get(&chat).copied().unwrap_or(0)
                    && participants.iter().any(|id| self.is_me(id))
                {
                    let _ = self.archive.set_left(&chat, false);
                }
                if let Some(expiration) = ephemeral_expiration {
                    let _ = self.archive.set_ephemeral(
                        &chat,
                        expiration,
                        ephemeral_setting_timestamp.unwrap_or_default(),
                    );
                }
                self.emit_chat(&chat);
            }
        }
    }
}
