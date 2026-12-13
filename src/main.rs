#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord;
mod gui;
mod scanner;
mod token_finder;

use chrono::{Duration as ChronoDuration, Utc};
use clap::Parser;
use discord::{DiscordClient, Message, Relationship};
use eframe::egui;
use gui::CleanupApp;
use scanner::{build_keywords, is_spam_message, run_background_scan, ScanConfig, ScanState};
use std::sync::Arc;
use tokio::sync::RwLock;
use token_finder::find_system_tokens;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "discord-ignore-cleanup",
    about = "Inspect ignored Discord accounts, delete spam DMs, and unignore users."
)]
struct Args {
    /// Discord user token (optional in GUI mode; auto-detected from local system if omitted)
    #[arg(long, env = "DISCORD_TOKEN")]
    token: Option<String>,

    /// Auto-detect Discord token from local system storage in --headless mode
    #[arg(long, default_value_t = false)]
    auto_token: bool,

    /// Run in terminal-only mode without opening the desktop GUI
    #[arg(long, default_value_t = false)]
    headless: bool,

    /// Preview matching messages and users without deleting or unignoring (headless mode)
    #[arg(long, default_value_t = false)]
    dry_run: bool,

    /// Only inspect/delete messages sent within the last N hours (0 = no time limit)
    #[arg(long, default_value_t = 168)]
    hours: i64,

    /// Number of recent messages to fetch per DM channel (max 100)
    #[arg(long, default_value_t = 50)]
    limit: u8,

    /// Delay between API actions in milliseconds to avoid rate-limit locks
    #[arg(long, default_value_t = 1200)]
    delay_ms: u64,

    /// Extra keywords to match in message content/embeds (comma-separated)
    #[arg(long, value_delimiter = ',')]
    keywords: Vec<String>,

    /// Match all messages sent by you in the time window (ignores keyword/attachment filters)
    #[arg(long, default_value_t = false)]
    all_mine: bool,

    /// Do not treat image/file attachments alone as a spam match
    #[arg(long, default_value_t = false)]
    no_attachments: bool,

    /// Skip deleting messages and only unignore users (headless mode)
    #[arg(long, default_value_t = false)]
    only_unignore: bool,

    /// Delete matching messages but keep users ignored (headless mode)
    #[arg(long, default_value_t = false)]
    only_delete: bool,
}

async fn run_headless(client: &DiscordClient, args: &Args) -> Result<(), String> {
    let me = client.get_me().await?;
    println!(
        "Authenticated as: {} ({}) [id: {}]",
        me.global_name.as_deref().unwrap_or(&me.username),
        me.username,
        me.id
    );

    if args.dry_run {
        println!("[DRY RUN] No messages will be deleted and no users will be unignored.");
    }

    let relationships = client.get_relationships().await?;
    let ignored: Vec<Relationship> = relationships
        .into_iter()
        .filter(|r| r.user_ignored)
        .collect();

    println!("Found {} ignored account(s).", ignored.len());
    if ignored.is_empty() {
        return Ok(());
    }

    let open_dms = client.get_open_dms().await?;
    let mut dm_map: std::collections::HashMap<String, String> = open_dms
        .into_iter()
        .map(|d| (d.recipient.id, d.channel_id))
        .collect();
    let keywords = build_keywords(&args.keywords);
    let cutoff = if args.hours > 0 {
        Some(Utc::now() - ChronoDuration::hours(args.hours))
    } else {
        None
    };

    let mut total_deleted = 0usize;
    let mut total_unignored = 0usize;
    let mut errors = 0usize;
    let total = ignored.len();

    for (idx, rel) in ignored.iter().enumerate() {
        let user_id = &rel.id;
        let label = rel
            .user
            .as_ref()
            .map(|u| format!("@{} ({})", u.username, u.id))
            .unwrap_or_else(|| user_id.clone());

        println!("[{}/{}] Processing {label}", idx + 1, total);

        if !args.only_unignore {
            let channel_id = match dm_map.get(user_id) {
                Some(id) => id.clone(),
                None => match client.open_dm(user_id).await {
                    Ok(id) => {
                        dm_map.insert(user_id.clone(), id.clone());
                        client.pace().await;
                        id
                    }
                    Err(e) => {
                        eprintln!("  [error] failed to open DM with {label}: {e}");
                        errors += 1;
                        continue;
                    }
                },
            };

            match client.get_messages(&channel_id, args.limit).await {
                Ok(messages) => {
                    client.pace().await;
                    let matches: Vec<&Message> = messages
                        .iter()
                        .filter(|m| {
                            is_spam_message(
                                m,
                                &me.id,
                                cutoff,
                                &keywords,
                                args.all_mine,
                                !args.no_attachments,
                            )
                        })
                        .collect();

                    for msg in matches {
                        let preview: String = msg.content.chars().take(60).collect();
                        if args.dry_run {
                            println!(
                                "  [dry-run] would delete msg {} (attachments={}, text={:?})",
                                msg.id,
                                msg.attachments.len(),
                                preview
                            );
                        } else {
                            match client.delete_message(&channel_id, &msg.id).await {
                                Ok(()) => {
                                    println!("  deleted msg {}", msg.id);
                                    total_deleted += 1;
                                }
                                Err(e) => {
                                    eprintln!("  [error] failed to delete msg {}: {e}", msg.id);
                                    errors += 1;
                                }
                            }
                            client.pace().await;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("  [error] failed to fetch messages for {label}: {e}");
                    errors += 1;
                }
            }
        }

        if !args.only_delete {
            if args.dry_run {
                println!("  [dry-run] would unignore {label}");
            } else {
                match client.unignore_user(user_id).await {
                    Ok(()) => {
                        println!("  unignored {label}");
                        total_unignored += 1;
                    }
                    Err(e) => {
                        eprintln!("  [error] failed to unignore {label}: {e}");
                        errors += 1;
                    }
                }
                client.pace().await;
            }
        }
    }

    println!(
        "\nDone. Deleted messages: {total_deleted}, Unignored users: {total_unignored}, Errors: {errors}"
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    if args.headless {
        let token = match args.token.as_deref() {
            Some(t) if !t.trim().is_empty() => t.to_string(),
            _ if args.auto_token => {
                let detected = find_system_tokens();
                let first = detected
                    .into_iter()
                    .next()
                    .ok_or("No Discord token found on system")?;
                println!("Auto-detected token from {}", first.source);
                first.token
            }
            _ => {
                return Err(
                    "--token, DISCORD_TOKEN, or --auto-token is required in --headless mode"
                        .into(),
                );
            }
        };

        let client = DiscordClient::new(&token, args.delay_ms)?;
        rt.block_on(run_headless(&client, &args))?;
        return Ok(());
    }

    let scan_cfg = ScanConfig {
        limit: args.limit,
        keywords: args.keywords.clone(),
        all_mine: args.all_mine,
        match_attachments: !args.no_attachments,
        only_ignored: false,
    };

    let initial_client = match args.token.as_deref() {
        Some(t) if !t.trim().is_empty() => Some(Arc::new(DiscordClient::new(t, args.delay_ms)?)),
        _ => None,
    };

    let mut initial_state = ScanState::new();
    if initial_client.is_some() {
        initial_state.scanning = true;
    } else {
        initial_state.push_log("Ready. Click Connect to authenticate, then Scan.");
    }

    let state = Arc::new(RwLock::new(initial_state));
    if let Some(c) = initial_client.clone() {
        rt.spawn(run_background_scan(
            state.clone(),
            c,
            scan_cfg.clone(),
            args.hours,
        ));
    }

    let client_slot = Arc::new(RwLock::new(initial_client));
    let rt_handle = rt.handle().clone();
    let initial_token = args.token.clone();
    let default_hours = args.hours;
    let default_delay_ms = args.delay_ms;

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 740.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Discord Ignore & Spam Cleanup",
        native_options,
        Box::new(move |_cc| {
            Ok(Box::new(CleanupApp::new(
                rt_handle,
                state,
                client_slot,
                initial_token,
                scan_cfg,
                default_hours,
                default_delay_ms,
            )))
        }),
    )
    .map_err(|e| format!("GUI error: {e}"))?;

    Ok(())
}
