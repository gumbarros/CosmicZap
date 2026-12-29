//! Communities and their subgroups.

use super::*;

impl Worker {
    /// Cached WhatsApp Communities and their linked subgroups.
    pub(super) fn emit_communities(&self) {
        match self.archive.communities() {
            Ok(communities) => self.emit(Event::Communities(communities)),
            Err(error) => log::warn!("could not list communities: {error}"),
        }
    }

    /// Fetches participating WhatsApp Communities and their linked subgroups.
    pub(super) fn refresh_communities(&mut self) {
        let Some(client) = self.client.clone() else {
            self.emit(Event::CommunitiesRefreshFailed(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let commands = self.commands.clone();
        let session = self.account_session;
        self.communities_refresh_generation = self.communities_refresh_generation.wrapping_add(1);
        let generation = self.communities_refresh_generation;
        tokio::spawn(async move {
            let mut communities: Vec<(crate::model::CommunityInfo, bool)> = Vec::new();
            match client.community().fetch_participating_metadata().await {
                Ok(map) => {
                    for (jid, meta) in map {
                        let name = meta
                            .subject
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| jid.user.to_string());
                        let description = meta.description.filter(|s| !s.trim().is_empty());
                        communities.push((
                            crate::model::CommunityInfo {
                                id: jid.to_string(),
                                name,
                                description,
                                participant_count: meta.participant_count,
                                subgroups: Vec::new(),
                            },
                            false,
                        ));
                    }
                }
                Err(error) => {
                    log::warn!("could not fetch participating community metadata: {error}");
                    match client.community().list_participating().await {
                        Ok(overviews) => {
                            for ov in overviews {
                                let name = ov
                                    .subject
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| ov.id.user.to_string());
                                communities.push((
                                    crate::model::CommunityInfo {
                                        id: ov.id.to_string(),
                                        name,
                                        description: None,
                                        participant_count: ov.participant_count,
                                        subgroups: Vec::new(),
                                    },
                                    false,
                                ));
                            }
                        }
                        Err(overview_error) => {
                            log::warn!(
                                "could not list participating communities: {overview_error}"
                            );
                            let _ = commands.send(Command::CommunitiesRefreshFailed {
                                session,
                                generation,
                                error: overview_error.to_string(),
                            });
                            return;
                        }
                    }
                }
            }

            for (community, subgroups_loaded) in &mut communities {
                let Some(jid) = Self::jid_of(&community.id) else {
                    continue;
                };
                match client.community().get_subgroups(&jid).await {
                    Ok(subgroups) => {
                        let mut mapped: Vec<crate::model::CommunitySubgroup> = subgroups
                            .into_iter()
                            .map(|sg| {
                                let is_default = sg.is_default_sub_group();
                                let is_general_chat = sg.is_general_chat();
                                let is_hidden_group = sg.is_hidden_group();
                                crate::model::CommunitySubgroup {
                                    id: sg.id.to_string(),
                                    name: if sg.subject.trim().is_empty() {
                                        if is_default {
                                            "Announcements".to_owned()
                                        } else {
                                            sg.id.user.to_string()
                                        }
                                    } else {
                                        sg.subject
                                    },
                                    participant_count: sg.participant_count,
                                    is_default_sub_group: is_default,
                                    is_general_chat,
                                    is_hidden_group,
                                }
                            })
                            .collect();
                        mapped.sort_by(|a, b| {
                            b.is_default_sub_group
                                .cmp(&a.is_default_sub_group)
                                .then_with(|| b.is_general_chat.cmp(&a.is_general_chat))
                                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                        });
                        community.subgroups = mapped;
                        *subgroups_loaded = true;
                    }
                    Err(error) => {
                        log::warn!("could not fetch a community's subgroups: {error}");
                    }
                }
            }

            communities.sort_by_key(|(a, _)| a.name.to_lowercase());
            let _ = commands.send(Command::CommunitiesLoaded {
                session,
                generation,
                communities,
            });
        });
    }

    /// Joins a subgroup inside a WhatsApp Community.
    pub(super) fn join_community_subgroup(&mut self, community: ChatId, subgroup: ChatId) {
        let (Some(client), Some(community_jid), Some(subgroup_jid)) = (
            self.client.clone(),
            Self::jid_of(&community),
            Self::jid_of(&subgroup),
        ) else {
            self.emit(Event::SubgroupJoined {
                community,
                subgroup,
                error: Some(
                    crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
                ),
            });
            return;
        };
        let commands = self.commands.clone();
        let session = self.account_session;
        tokio::spawn(async move {
            let result = client
                .community()
                .join_subgroup(&community_jid, &subgroup_jid)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = commands.send(Command::JoinSubgroupResult {
                session,
                community,
                subgroup,
                result,
            });
        });
    }
}

impl Worker {
    /// Files a group's place in its community.
    pub(super) fn group_community_meta(
        &mut self,
        chat: ChatId,
        request_generation: u64,
        parent_group_jid: Option<ChatId>,
        is_parent_group: bool,
        is_default_sub_group: bool,
    ) {
        if request_generation != self.group_info.generation.get(&chat).copied().unwrap_or(0) {
            return;
        }
        let _ = self.archive.set_group_community_meta(
            &chat,
            parent_group_jid.as_deref(),
            is_parent_group,
            is_default_sub_group,
        );
    }

    /// Files the refreshed communities and their subgroups.
    pub(super) fn communities_loaded(
        &mut self,
        session: u64,
        generation: u64,
        communities: Vec<(crate::model::CommunityInfo, bool)>,
    ) {
        if session != self.account_session || generation != self.communities_refresh_generation {
            return;
        }
        if let Err(error) = self.archive.save_communities(&communities) {
            log::warn!("could not save communities: {error}");
        }
        self.emit_chats();
    }

    /// Reports that the communities could not be refreshed.
    pub(super) fn communities_refresh_failed(
        &mut self,
        session: u64,
        generation: u64,
        error: String,
    ) {
        if session != self.account_session || generation != self.communities_refresh_generation {
            return;
        }
        self.emit(Event::CommunitiesRefreshFailed(error));
    }

    /// Files a joined community subgroup and reports the result.
    pub(super) fn subgroup_joined(
        &mut self,
        session: u64,
        community: ChatId,
        subgroup: ChatId,
        result: Result<(), String>,
    ) {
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
                self.group_info.requested.remove(&subgroup);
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
}
