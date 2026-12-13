use crate::discord::{DiscordClient, Message, OpenDmChannel, Relationship, User};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Debug, Serialize, Clone)]
pub struct SpamMsgEntry {
    pub id: String,
    pub content: String,
    pub timestamp: String,
    pub attachments: Vec<String>,
    pub deleted: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct IgnoredUserEntry {
    pub user_id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
    pub rel_type: u8,
    pub channel_id: Option<String>,
    pub is_ignored: bool,
    pub unignored: bool,
    pub error: Option<String>,
    pub messages: Vec<SpamMsgEntry>,
}

#[derive(Debug, Serialize, Clone)]
pub struct ScanState {
    pub connected: bool,
    pub connect_error: Option<String>,
    pub account: Option<User>,
    pub ignored_total: usize,
    pub scanned_count: usize,
    pub spam_total: usize,
    pub deleted_count: usize,
    pub unignored_count: usize,
    pub scanning: bool,
    pub cleaning_all: bool,
    pub users: Vec<IgnoredUserEntry>,
    pub logs: Vec<String>,
}

impl ScanState {
    pub fn new() -> Self {
        Self {
            connected: false,
            connect_error: None,
            account: None,
            ignored_total: 0,
            scanned_count: 0,
            spam_total: 0,
            deleted_count: 0,
            unignored_count: 0,
            scanning: false,
            cleaning_all: false,
            users: Vec::new(),
            logs: Vec::new(),
        }
    }

    pub fn push_log(&mut self, msg: impl Into<String>) {
        let entry = msg.into();
        if self.logs.len() >= 100 {
            self.logs.remove(0);
        }
        self.logs.push(entry);
    }
}

#[derive(Clone)]
pub struct ScanConfig {
    pub limit: u8,
    pub keywords: Vec<String>,
    pub all_mine: bool,
    pub match_attachments: bool,
    pub only_ignored: bool,
}

pub fn build_keywords(extra: &[String]) -> Vec<String> {
    let mut kw: Vec<String> = [
        "mrbeast",
        "vyro",
        "casino",
        "promo",
        "bonus",
        "withdrawal",
        "http://",
        "https://",
        "discord.gg",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();

    for item in extra {
        let trimmed = item.trim().to_lowercase();
        if !trimmed.is_empty() && !kw.contains(&trimmed) {
            kw.push(trimmed);
        }
    }
    kw
}

pub fn is_spam_message(
    msg: &Message,
    my_id: &str,
    cutoff: Option<DateTime<Utc>>,
    keywords: &[String],
    all_mine: bool,
    match_attachments: bool,
) -> bool {
    if msg.author.id != my_id {
        return false;
    }

    if let Some(min_time) = cutoff {
        match DateTime::parse_from_rfc3339(&msg.timestamp) {
            Ok(ts) => {
                if ts.with_timezone(&Utc) < min_time {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }

    if all_mine {
        return true;
    }

    if match_attachments && !msg.attachments.is_empty() {
        return true;
    }

    let content_lower = msg.content.to_lowercase();
    if keywords.iter().any(|k| content_lower.contains(k)) {
        return true;
    }

    for embed in &msg.embeds {
        let combined = format!(
            "{} {} {}",
            embed.title.as_deref().unwrap_or(""),
            embed.description.as_deref().unwrap_or(""),
            embed.url.as_deref().unwrap_or("")
        )
        .to_lowercase();
        if keywords.iter().any(|k| combined.contains(k)) {
            return true;
        }
    }

    false
}

pub async fn run_background_scan(
    state: Arc<RwLock<ScanState>>,
    client: Arc<DiscordClient>,
    cfg: ScanConfig,
    hours: i64,
) {
    let me = match client.get_me().await {
        Ok(u) => u,
        Err(e) => {
            let mut s = state.write().await;
            s.scanning = false;
            s.connect_error = Some(e.clone());
            s.push_log(format!("Auth error: {e}"));
            return;
        }
    };

    let relationships = match client.get_relationships().await {
        Ok(r) => r,
        Err(e) => {
            let mut s = state.write().await;
            s.account = Some(me);
            s.scanning = false;
            s.push_log(format!("Failed to load relationships: {e}"));
            return;
        }
    };

    let ignored: Vec<Relationship> = relationships
        .into_iter()
        .filter(|r| r.user_ignored)
        .collect();

    let open_dms: Vec<OpenDmChannel> = match client.get_open_dms().await {
        Ok(list) => list,
        Err(e) => {
            let mut s = state.write().await;
            s.push_log(format!("Warning: could not preload open DMs: {e}"));
            Vec::new()
        }
    };

    let mut dm_map: HashMap<String, String> = open_dms
        .iter()
        .map(|d| (d.recipient.id.clone(), d.channel_id.clone()))
        .collect();

    struct ScanTarget {
        user_id: String,
        username: String,
        global_name: Option<String>,
        avatar: Option<String>,
        rel_type: u8,
        is_ignored: bool,
        known_channel: Option<String>,
    }

    let mut targets: Vec<ScanTarget> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for rel in &ignored {
        if !seen_ids.insert(rel.id.clone()) {
            continue;
        }
        let username = rel
            .user
            .as_ref()
            .map(|u| u.username.clone())
            .unwrap_or_else(|| rel.id.clone());
        let global_name = rel.user.as_ref().and_then(|u| u.global_name.clone());
        let avatar = rel.user.as_ref().and_then(|u| u.avatar.clone());
        targets.push(ScanTarget {
            user_id: rel.id.clone(),
            username,
            global_name,
            avatar,
            rel_type: rel.rel_type,
            is_ignored: true,
            known_channel: dm_map.get(&rel.id).cloned(),
        });
    }

    if !cfg.only_ignored {
        for dm in open_dms {
            if !seen_ids.insert(dm.recipient.id.clone()) {
                continue;
            }
            targets.push(ScanTarget {
                user_id: dm.recipient.id,
                username: dm.recipient.username,
                global_name: dm.recipient.global_name,
                avatar: dm.recipient.avatar,
                rel_type: 0,
                is_ignored: false,
                known_channel: Some(dm.channel_id),
            });
        }
    }

    {
        let mut s = state.write().await;
        s.connected = true;
        s.connect_error = None;
        s.account = Some(me.clone());
        s.ignored_total = targets.len();
        s.push_log(format!(
            "Loaded {} ignored account(s) + {} open DM(s). Scanning histories...",
            ignored.len(),
            targets.len().saturating_sub(ignored.len())
        ));
    }

    let keywords = build_keywords(&cfg.keywords);
    let cutoff = if hours > 0 {
        Some(Utc::now() - ChronoDuration::hours(hours))
    } else {
        None
    };

    for target in targets {
        let user_id = target.user_id;

        let mut entry = IgnoredUserEntry {
            user_id: user_id.clone(),
            username: target.username,
            global_name: target.global_name,
            avatar: target.avatar,
            rel_type: target.rel_type,
            channel_id: None,
            is_ignored: target.is_ignored,
            unignored: !target.is_ignored,
            error: None,
            messages: Vec::new(),
        };

        let ch_res = match target.known_channel.or_else(|| dm_map.get(&user_id).cloned()) {
            Some(id) => Ok(id),
            None => match client.open_dm(&user_id).await {
                Ok(id) => {
                    dm_map.insert(user_id.clone(), id.clone());
                    client.pace().await;
                    Ok(id)
                }
                Err(e) => Err(e),
            },
        };

        match ch_res {
            Ok(channel_id) => {
                entry.channel_id = Some(channel_id.clone());
                match client.get_messages(&channel_id, cfg.limit).await {
                    Ok(msgs) => {
                        client.pace().await;
                        for m in msgs {
                            if is_spam_message(
                                &m,
                                &me.id,
                                cutoff,
                                &keywords,
                                cfg.all_mine,
                                cfg.match_attachments,
                            ) {
                                entry.messages.push(SpamMsgEntry {
                                    id: m.id,
                                    content: m.content,
                                    timestamp: m.timestamp,
                                    attachments: m
                                        .attachments
                                        .into_iter()
                                        .map(|a| a.filename)
                                        .collect(),
                                    deleted: false,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        entry.error = Some(e);
                    }
                }
            }
            Err(e) => {
                entry.error = Some(e);
            }
        }

        let spam_found = entry.messages.len();
        let should_include = entry.is_ignored || spam_found > 0;
        let mut s = state.write().await;
        s.scanned_count += 1;
        s.spam_total += spam_found;
        if should_include {
            s.users.push(entry);
        }
    }

    let mut s = state.write().await;
    s.scanning = false;
    let summary = format!(
        "Scan complete: {} channel(s) scanned, {} spam message(s) detected.",
        s.scanned_count, s.spam_total
    );
    s.push_log(summary);
}

pub async fn delete_single_message(
    state: Arc<RwLock<ScanState>>,
    client: Arc<DiscordClient>,
    user_id: String,
    channel_id: String,
    message_id: String,
) {
    if let Err(e) = client.delete_message(&channel_id, &message_id).await {
        let mut s = state.write().await;
        s.push_log(format!("Error deleting msg {message_id}: {e}"));
        return;
    }

    let mut s = state.write().await;
    s.deleted_count += 1;
    if let Some(u) = s.users.iter_mut().find(|u| u.user_id == user_id) {
        if let Some(m) = u.messages.iter_mut().find(|m| m.id == message_id) {
            m.deleted = true;
        }
    }
    s.push_log(format!("Deleted message {message_id} for user {user_id}"));
}

pub async fn unignore_single_user(
    state: Arc<RwLock<ScanState>>,
    client: Arc<DiscordClient>,
    user_id: String,
) {
    let already_unignored = {
        let s = state.read().await;
        s.users
            .iter()
            .find(|u| u.user_id == user_id)
            .map(|u| u.unignored)
            .unwrap_or(false)
    };
    if already_unignored {
        return;
    }

    if let Err(e) = client.unignore_user(&user_id).await {
        let mut s = state.write().await;
        s.push_log(format!("Error unignoring {user_id}: {e}"));
        return;
    }

    let mut s = state.write().await;
    s.unignored_count += 1;
    if let Some(u) = s.users.iter_mut().find(|u| u.user_id == user_id) {
        u.unignored = true;
    }
    s.push_log(format!("Unignored user {user_id}"));
}

pub async fn clean_user_all(
    state: Arc<RwLock<ScanState>>,
    client: Arc<DiscordClient>,
    user_id: String,
) {
    let user_opt = {
        let s = state.read().await;
        s.users.iter().find(|u| u.user_id == user_id).cloned()
    };

    let Some(user) = user_opt else {
        return;
    };

    if let Some(ch_id) = user.channel_id.as_deref() {
        for msg in &user.messages {
            if msg.deleted {
                continue;
            }
            delete_single_message(
                state.clone(),
                client.clone(),
                user.user_id.clone(),
                ch_id.to_string(),
                msg.id.clone(),
            )
            .await;
            client.pace().await;
        }
    }

    if user.is_ignored && !user.unignored {
        unignore_single_user(state, client, user.user_id).await;
    }
}

pub async fn run_clean_all(state: Arc<RwLock<ScanState>>, client: Arc<DiscordClient>) {
    let snapshot: Vec<IgnoredUserEntry> = {
        let mut s = state.write().await;
        if s.cleaning_all {
            return;
        }
        s.cleaning_all = true;
        s.push_log("Starting full cleanup of remaining spam messages and ignored users...");
        s.users.clone()
    };

    for user in snapshot {
        if let Some(ch_id) = user.channel_id.as_deref() {
            for msg in &user.messages {
                if msg.deleted {
                    continue;
                }
                match client.delete_message(ch_id, &msg.id).await {
                    Ok(()) => {
                        let mut s = state.write().await;
                        s.deleted_count += 1;
                        if let Some(u) = s.users.iter_mut().find(|u| u.user_id == user.user_id) {
                            if let Some(m) = u.messages.iter_mut().find(|m| m.id == msg.id) {
                                m.deleted = true;
                            }
                        }
                    }
                    Err(e) => {
                        let mut s = state.write().await;
                        s.push_log(format!("Failed deleting {}: {e}", msg.id));
                    }
                }
                client.pace().await;
            }
        }

        if user.is_ignored && !user.unignored {
            match client.unignore_user(&user.user_id).await {
                Ok(()) => {
                    let mut s = state.write().await;
                    s.unignored_count += 1;
                    if let Some(u) = s.users.iter_mut().find(|u| u.user_id == user.user_id) {
                        u.unignored = true;
                    }
                }
                Err(e) => {
                    let mut s = state.write().await;
                    s.push_log(format!("Failed unignoring {}: {e}", user.username));
                }
            }
            client.pace().await;
        }
    }

    let mut s = state.write().await;
    s.cleaning_all = false;
    let summary = format!(
        "Full cleanup finished. Deleted: {}, Unignored: {}",
        s.deleted_count, s.unignored_count
    );
    s.push_log(summary);
}
