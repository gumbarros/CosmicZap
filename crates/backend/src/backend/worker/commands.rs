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
            } => self.emit_forward_limit(from_chat, messages),
            Command::SaveDraft { chat, text } => self.save_draft(chat, text),
            Command::Composing { chat, composing } => self.send_composing(chat, composing),
            Command::MarkRead { chat, receipts } => self.mark_read(chat, receipts),
            Command::MarkUnread(chat) => self.mark_unread(chat),
            Command::WatchReceipts(watch) => {
                self.receipts_watch = watch;
                self.emit_receipts();
            }
            Command::ReadSyncFinished {
                chat,
                through,
                success,
            } => self.read_sync_finished(chat, through, success),
            Command::UnreadSyncFinished {
                chat,
                marked_at,
                success,
            } => self.unread_sync_finished(chat, marked_at, success),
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
            } => self.star_answered(chat, message, starred, generation, session, result),
            Command::ListChatShared { chat, request } => self.load_chat_media(chat, request),
            Command::EnsureChat { chat, name } => self.open_chat_row(chat, name),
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
            } => self.message_deleted_for_me(generation, chat, id, outcome),
            Command::PickFiles { chat, documents } => self.pick_files(chat, documents),
            Command::LoadStorageStats { token } => self.measure_storage(token, false),
            Command::ClearMediaCache { token } => self.measure_storage(token, true),
            Command::StorageMeasured {
                stats,
                token,
                cleared,
            } => self.storage_measured(stats, token, cleared),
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
            Command::ImportStickerUrl { url } => self.import_sticker_url(url),
            Command::SetLocale(locale) => self.locale = locale,
            Command::SetProxy(setting) => self.set_proxy(setting).await,
            Command::SetPreferredDevices(devices) => self.preferred_devices = devices,
            Command::SetDownloadFolder(folder) => self.set_download_folder(folder),
            Command::SetKeepChatsArchived(keep) => self.unarchive.keep_archived = keep,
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
            Command::PickChatSound(chat) => self.pick_chat_sound(chat),
            Command::PickDownloadFolder => self.pick_download_folder(),
            Command::PickWallpaperImage => self.pick_wallpaper_image(),
            Command::RemoveWallpaperImage => crate::wallpaper::remove(&self.dirs.state),
            Command::SetProfile { name, about } => self.set_profile(name, about),
            Command::PickProfilePicture => self.pick_profile_picture(),
            Command::SetProfilePicture(bytes) => self.set_profile_picture(bytes),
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
            Command::PickGroupPicture(chat) => self.pick_group_picture(chat),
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
                session,
                name,
                about,
                picture,
            } => {
                if session == self.account_session {
                    self.profile_saved(name, about, picture);
                }
            }
            Command::ProfileFailed { session, error } => {
                if session == self.account_session {
                    self.emit(Event::Error(error));
                }
            }
            Command::PickNotificationSound { mention, root } => {
                self.pick_notification_sound(mention, root)
            }
            Command::AdoptSound {
                mention,
                from,
                root,
            } => self.adopt_sound(mention, from, root),
            Command::AdoptChatSounds => self.adopt_chat_sounds(),
            Command::ChatSoundsAdopted(copied) => self.chat_sounds_adopted(copied),
            Command::SaveAttachmentAs { source, name } => self.save_attachment_as(source, name),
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
            } => self.show_file_in_folder(chat, message, path),
            Command::OpenLog(path) => self.open_log(path),
            Command::SaveAttachments { files } => self.save_attachments(files),
            Command::PrepareClipboardImage(path) => self.prepare_clipboard_image(path),
            Command::PickStickerPicture => self.pick_sticker_picture(),
            Command::StickerPicturePicked { result } => self.sticker_picture_picked(result),
            Command::MakeSticker {
                source,
                crop,
                transparent,
                emojis,
                chat,
                quoting,
            } => self.make_sticker(source, crop, transparent, emojis, chat, quoting),
            Command::StickerMade {
                result,
                chat,
                quoting,
            } => self.sticker_made(result, chat, quoting),
            Command::PreparePicturePreview {
                target,
                width,
                height,
                rgba,
            } => self.prepare_picture_preview(target, width, height, rgba),
            Command::PicturePreviewReady { target, image } => {
                self.emit(Event::PicturePreviewReady { target, image });
            }
            Command::InspectPicture { target, path } => self.inspect_picture(target, path),
            Command::PictureInspected { target, result } => {
                let result = result.map_err(|error| sticker_failure(self.locale, &error));
                self.emit(Event::PictureInspected { target, result });
            }
            Command::SamplePicture { target, origin } => self.sample_picture(target, origin),
            Command::PictureSampled { target, result } => {
                self.emit(Event::PictureSampled { target, result });
            }
            Command::ApplyPictureEdit { target, origin } => self.apply_picture_edit(target, origin),
            Command::PictureEdited { target, result } => {
                let result = result.map_err(|error| sticker_failure(self.locale, &error));
                self.emit(Event::PictureEdited { target, result });
            }
            Command::PickStickerArchive => self.pick_sticker_archive(),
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
            } => self.contact_saved(generation, id, name, first_name, error),
            Command::NewContact {
                request,
                phone,
                full_name,
                first_name,
                to_phone,
            } => self.new_contact(request, phone, full_name, first_name, to_phone),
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
                self.contact_checked(request, phone, full_name, first_name, to_phone, registered);
            }
            Command::StickerPackImported { result } => self.sticker_pack_imported(result),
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
            } => self.start_gif_search(query, key, offset, request),
            Command::FetchGifAnimation { id, url, extension } => {
                self.fetch_gif_animation(id, url, extension)
            }
            Command::ReceiptsPrivacy { disabled } => {
                self.emit(Event::ReceiptsPrivacy { disabled });
            }
            Command::AccountPrivacy { values, failed } => {
                self.emit(Event::AccountPrivacy { values, failed });
            }
            Command::FetchAccountPrivacy => self.fetch_account_privacy(),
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
            Command::PreviewInvite(target) => self.preview_invite(target),
            Command::JoinInvite(target) => self.join_invite(target),
            Command::InviteJoined {
                session,
                target,
                result,
            } => self.invite_joined(session, target, result),
            Command::InspectUpdate => self.inspect_update(),
            Command::DownloadUpdate { release, source } => self.download_update(release, source),
            Command::InstallUpdate {
                prepared,
                arguments,
            } => self.install_update(prepared, arguments),
            Command::CheckForUpdates => self.check_for_updates(),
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
            Command::CreateStickerPack { name } => self.create_sticker_pack(name),
            Command::SetStickerPack {
                pack,
                sticker,
                member,
            } => self.set_sticker_pack(pack, sticker, member),
            Command::RecentStickers => {
                self.fetch_missing_stickers();
                self.emit_stickers();
            }
            Command::StickerFetched { hash, result } => self.sticker_fetched(hash, result),
            Command::MeInfo { session, about } => {
                if session == self.account_session {
                    self.me_info(about);
                }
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
            Command::DeleteChat(chat) => self.delete_chat(chat),
            Command::ChatDeleted {
                session,
                chat,
                deleted,
                through,
            } => {
                if session == self.account_session {
                    self.chat_deleted(chat, deleted, through);
                }
            }
            Command::ClearChat(chat) => self.clear_chat(chat),
            Command::ChatCleared {
                session,
                chat,
                cleared,
                through,
            } => {
                if session == self.account_session {
                    self.chat_cleared(chat, cleared, through);
                }
            }
            Command::SetPinned(chat, pinned) => self.set_chat_pinned(chat, pinned),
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
                if self.stars.session != session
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
            Command::ChannelMutes(mutes) => self.channel_mutes_listed(mutes),
            Command::ChannelNames { generation, names } => {
                self.channel_names_listed(generation, names)
            }
            Command::ChannelPictures(list) => self.channel_pictures_listed(list),
            Command::SetFavorite(chat, favorite) => self.set_favorite_chat(&chat, favorite),
            Command::FavoritesSent {
                through,
                at,
                success,
            } => self.favorites_sent(through, at, success),
            Command::SetMuted(chat, until) => self.set_chat_muted(chat, until),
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
            Command::SetLocked(chat, locked) => self.set_chat_locked(chat, locked),
            Command::PairWithPhone(phone) => self.pair_with_phone(phone),
            Command::PairCode { result } => self.pair_code_received(result),
            Command::Unlink => self.unlink().await,
            Command::RemoveAccount => self.remove_account().await,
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
                if request_generation == self.group_info.generation.get(&chat).copied().unwrap_or(0)
                {
                    self.handle_failed_group(chat, permanent);
                }
            }
            Command::Sent { chat, id, error } => self.message_sent(chat, id, error),
            Command::Downloaded {
                card,
                chat,
                id,
                result,
            } => self.downloaded(chat, id, card, result),
            Command::DownloadMotion { chat, message } => self.download_motion(chat, message),
            Command::MotionDownloaded { chat, id, result } => {
                self.motion_downloaded(chat, id, result)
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
            } => self.group_community_meta(
                chat,
                request_generation,
                parent_group_jid,
                is_parent_group,
                is_default_sub_group,
            ),
            Command::CommunitiesLoaded {
                session,
                generation,
                communities,
            } => self.communities_loaded(session, generation, communities),
            Command::CommunitiesRefreshFailed {
                session,
                generation,
                error,
            } => self.communities_refresh_failed(session, generation, error),
            Command::JoinCommunitySubgroup {
                community,
                subgroup,
            } => self.join_community_subgroup(community, subgroup),
            Command::JoinSubgroupResult {
                session,
                community,
                subgroup,
                result,
            } => self.subgroup_joined(session, community, subgroup, result),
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
                if request_generation != self.group_info.generation.get(&chat).copied().unwrap_or(0)
                {
                    return;
                }
                // A snapshot asked for before a rename made here was confirmed
                // may still carry the old subject: keep ours.
                let name = name.filter(|_| {
                    subject_generation
                        >= self
                            .group_info
                            .subject_generation
                            .get(&chat)
                            .copied()
                            .unwrap_or(0)
                });
                if name.as_deref().is_none_or(|name| name.trim().is_empty()) {
                    self.handle_failed_group(chat.clone(), false);
                } else {
                    self.group_info.tries.remove(&chat);
                    self.group_info.retry.retain(|(_, id)| id != &chat);
                }
                // A snapshot asked for before a permission or member change
                // made here was accepted may predate it: keep what we filed.
                let current = settings_generation
                    >= self
                        .group_info
                        .settings_generation
                        .get(&chat)
                        .copied()
                        .unwrap_or(0);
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
                let renamed_in_community = self
                    .archive
                    .set_group_info(&chat, name.as_deref(), &participants, read_only)
                    .unwrap_or(false);
                if current {
                    let _ = self.archive.set_group_rights(&chat, info_locked, admin);
                    let _ = self.archive.set_group_settings(&chat, &settings);
                }
                if description_generation
                    >= self
                        .group_info
                        .description_generation
                        .get(&chat)
                        .copied()
                        .unwrap_or(0)
                {
                    let _ = self.archive.set_group_description(&chat, &description);
                }
                // Metadata that lists us again means we are back in, so a
                // remembered leave no longer holds. Only a snapshot asked for
                // after the leave counts: one already in flight when it was
                // confirmed still lists us and would undo it.
                if leave_generation
                    >= self
                        .group_info
                        .leave_generation
                        .get(&chat)
                        .copied()
                        .unwrap_or(0)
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
                if renamed_in_community {
                    self.emit_communities();
                }
            }
        }
    }
}
