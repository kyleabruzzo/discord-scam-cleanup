use crate::discord::DiscordClient;
use crate::scanner::{
    clean_user_all, delete_single_message, run_background_scan, run_clean_all,
    unignore_single_user, IgnoredUserEntry, ScanConfig, ScanState,
};
use crate::token_finder::{find_system_tokens, DetectedToken};
use eframe::egui::{self, Color32, Margin, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::RwLock;

// Apple Dark Frosted Glass Palette (valid premultiplied RGBA: R,G,B <= A)
const BG_BASE: Color32 = Color32::from_rgb(11, 12, 15);
const GLASS_PANEL: Color32 = Color32::from_rgba_premultiplied(15, 16, 20, 210);
const GLASS_CARD: Color32 = Color32::from_rgba_premultiplied(21, 22, 27, 190);
const GLASS_CARD_HOVER: Color32 = Color32::from_rgba_premultiplied(33, 35, 43, 210);
const GLASS_SELECTED: Color32 = Color32::from_rgba_premultiplied(50, 53, 66, 220);
const GLASS_INPUT: Color32 = Color32::from_rgba_premultiplied(12, 13, 16, 220);

const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(16, 16, 16, 16);
const BORDER_FOCUS: Color32 = Color32::from_rgba_premultiplied(42, 42, 42, 42);

const ACCENT_WHITE: Color32 = Color32::from_rgb(242, 242, 247);
const ACCENT_BLUE: Color32 = Color32::from_rgb(10, 132, 255);
const STATUS_GREEN: Color32 = Color32::from_rgb(48, 209, 88);
const STATUS_RED: Color32 = Color32::from_rgb(255, 69, 58);
const STATUS_AMBER: Color32 = Color32::from_rgb(255, 159, 10);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 242, 247);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(142, 142, 147);
const TEXT_TERTIARY: Color32 = Color32::from_rgb(92, 92, 98);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    All,
    WithSpam,
    Pending,
    Cleaned,
}

enum AvatarEntry {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

struct AvatarResult {
    user_id: String,
    rgba: Option<(usize, usize, Vec<u8>)>,
}

pub struct CleanupApp {
    rt: Handle,
    state: Arc<RwLock<ScanState>>,
    client: Arc<RwLock<Option<Arc<DiscordClient>>>>,

    token_input: String,
    show_token: bool,
    detected_tokens: Vec<DetectedToken>,
    selected_detected_idx: usize,
    token_source_label: Option<String>,

    hours_input: i64,
    delay_ms_input: u64,
    limit_input: u8,
    keywords_input: String,
    all_mine: bool,
    match_attachments: bool,
    only_ignored: bool,

    search_query: String,
    filter_mode: FilterMode,
    selected_user_id: Option<String>,
    pending_token_pick: Arc<RwLock<Option<(usize, String, String)>>>,

    theme_applied: bool,
    started_at: Instant,
    glow_tex: Option<egui::TextureHandle>,
    avatars: HashMap<String, AvatarEntry>,
    avatar_inbox: Arc<RwLock<Vec<AvatarResult>>>,
    avatar_http: reqwest::Client,
}

impl CleanupApp {
    pub fn new(
        rt: Handle,
        state: Arc<RwLock<ScanState>>,
        client: Arc<RwLock<Option<Arc<DiscordClient>>>>,
        initial_token: Option<String>,
        scan_cfg: ScanConfig,
        default_hours: i64,
        default_delay_ms: u64,
    ) -> Self {
        let detected = find_system_tokens();
        let (token_input, token_source_label) = match initial_token {
            Some(t) if !t.trim().is_empty() => (t, Some("CLI / Env".to_string())),
            _ => {
                if let Some(first) = detected.first() {
                    (
                        first.token.clone(),
                        Some(format!("Checking {} token(s)...", detected.len())),
                    )
                } else {
                    (String::new(), None)
                }
            }
        };

        let pending_token_pick = Arc::new(RwLock::new(None));
        if token_source_label
            .as_deref()
            .map(|l| l.starts_with("Checking"))
            .unwrap_or(false)
        {
            Self::spawn_token_validation(
                &rt,
                detected.clone(),
                pending_token_pick.clone(),
                state.clone(),
            );
        }

        let avatar_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();

        Self {
            rt,
            state,
            client,
            token_input,
            show_token: false,
            detected_tokens: detected,
            selected_detected_idx: 0,
            token_source_label,
            hours_input: default_hours,
            delay_ms_input: default_delay_ms,
            limit_input: scan_cfg.limit,
            keywords_input: scan_cfg.keywords.join(", "),
            all_mine: scan_cfg.all_mine,
            match_attachments: scan_cfg.match_attachments,
            only_ignored: scan_cfg.only_ignored,
            search_query: String::new(),
            filter_mode: FilterMode::All,
            selected_user_id: None,
            pending_token_pick,
            theme_applied: false,
            started_at: Instant::now(),
            glow_tex: None,
            avatars: HashMap::new(),
            avatar_inbox: Arc::new(RwLock::new(Vec::new())),
            avatar_http,
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.theme_applied {
            return;
        }
        self.theme_applied = true;

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = GLASS_PANEL;
        visuals.extreme_bg_color = GLASS_INPUT;
        visuals.faint_bg_color = GLASS_CARD;

        visuals.widgets.noninteractive.bg_fill = GLASS_CARD;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

        visuals.widgets.inactive.bg_fill = GLASS_CARD;
        visuals.widgets.inactive.weak_bg_fill = GLASS_CARD;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.inactive.rounding = Rounding::same(7.0);

        visuals.widgets.hovered.bg_fill = GLASS_CARD_HOVER;
        visuals.widgets.hovered.weak_bg_fill = GLASS_CARD_HOVER;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_FOCUS);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.hovered.rounding = Rounding::same(7.0);

        visuals.widgets.active.bg_fill = GLASS_SELECTED;
        visuals.widgets.active.weak_bg_fill = GLASS_SELECTED;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, BORDER_FOCUS);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.active.rounding = Rounding::same(7.0);

        visuals.selection.bg_fill = GLASS_SELECTED;
        visuals.selection.stroke = Stroke::new(1.0_f32, BORDER_FOCUS);
        ctx.set_visuals(visuals);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        ctx.set_style(style);
    }

    fn ensure_glow_texture(&mut self, ctx: &egui::Context) -> &egui::TextureHandle {
        self.glow_tex.get_or_insert_with(|| {
            let size = 128usize;
            let mut pixels = Vec::with_capacity(size * size * 4);
            let half = (size as f32 - 1.0) * 0.5;
            for y in 0..size {
                for x in 0..size {
                    let dx = (x as f32 - half) / half;
                    let dy = (y as f32 - half) / half;
                    let d2 = dx * dx + dy * dy;
                    let alpha = ((-d2 * 3.4).exp() * 255.0).clamp(0.0, 255.0) as u8;
                    pixels.extend_from_slice(&[255, 255, 255, alpha]);
                }
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([size, size], &pixels);
            ctx.load_texture("ambient_glow", img, egui::TextureOptions::LINEAR)
        })
    }

    fn paint_animated_blur_bg(&mut self, ctx: &egui::Context) {
        let rect = ctx.screen_rect();
        let tex_id = self.ensure_glow_texture(ctx).id();
        let painter = ctx.layer_painter(egui::LayerId::background());
        painter.rect_filled(rect, Rounding::ZERO, BG_BASE);

        let t = self.started_at.elapsed().as_secs_f32();
        let w = rect.width();
        let h = rect.height();
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

        let orbs = [
            (
                Pos2::new(
                    rect.left() + w * (0.24 + 0.14 * (t * 0.25).sin()),
                    rect.top() + h * (0.22 + 0.12 * (t * 0.20).cos()),
                ),
                w.max(h) * 0.85,
                Color32::from_rgba_unmultiplied(90, 110, 145, 36),
            ),
            (
                Pos2::new(
                    rect.left() + w * (0.78 + 0.13 * (t * 0.18 + 1.3).cos()),
                    rect.top() + h * (0.72 + 0.14 * (t * 0.22 + 0.8).sin()),
                ),
                w.max(h) * 0.90,
                Color32::from_rgba_unmultiplied(78, 84, 108, 34),
            ),
            (
                Pos2::new(
                    rect.left() + w * (0.50 + 0.16 * (t * 0.14 + 2.7).sin()),
                    rect.top() + h * (0.48 + 0.11 * (t * 0.17 + 2.0).cos()),
                ),
                w.max(h) * 0.72,
                Color32::from_rgba_unmultiplied(110, 118, 134, 22),
            ),
        ];

        for (center, diameter, tint) in orbs {
            let orb_rect = Rect::from_center_size(center, Vec2::splat(diameter));
            painter.image(tex_id, orb_rect, uv, tint);
        }
    }

    fn drain_avatars(&mut self, ctx: &egui::Context) {
        let results = self.rt.block_on(async {
            let mut inbox = self.avatar_inbox.write().await;
            std::mem::take(&mut *inbox)
        });

        for res in results {
            match res.rgba {
                Some((w, h, pixels)) => {
                    let color_img = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
                    let tex = ctx.load_texture(
                        format!("avatar_{}", res.user_id),
                        color_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.avatars.insert(res.user_id, AvatarEntry::Ready(tex));
                }
                None => {
                    self.avatars.insert(res.user_id, AvatarEntry::Failed);
                }
            }
        }
    }

    fn ensure_avatar(&mut self, user_id: &str, avatar_hash: Option<&str>) {
        if self.avatars.contains_key(user_id) {
            return;
        }
        self.avatars
            .insert(user_id.to_string(), AvatarEntry::Loading);

        let url = match avatar_hash {
            Some(hash) if !hash.is_empty() => {
                format!("https://cdn.discordapp.com/avatars/{user_id}/{hash}.png?size=64")
            }
            _ => {
                let idx = user_id
                    .parse::<u64>()
                    .map(|id| (id >> 22) % 6)
                    .unwrap_or(0);
                format!("https://cdn.discordapp.com/embed/avatars/{idx}.png")
            }
        };

        let http = self.avatar_http.clone();
        let inbox = self.avatar_inbox.clone();
        let uid = user_id.to_string();

        self.rt.spawn(async move {
            let rgba = match http.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                    Ok(bytes) => match image::load_from_memory(&bytes) {
                        Ok(img) => {
                            let rgba_img = img.to_rgba8();
                            let (w, h) = (rgba_img.width() as usize, rgba_img.height() as usize);
                            Some((w, h, rgba_img.into_raw()))
                        }
                        Err(_) => None,
                    },
                    Err(_) => None,
                },
                _ => None,
            };

            let mut guard = inbox.write().await;
            guard.push(AvatarResult { user_id: uid, rgba });
        });
    }

    fn draw_avatar(&self, ui: &mut egui::Ui, user_id: &str, fallback_name: &str, size: f32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        let painter = ui.painter();
        let center = rect.center();
        let radius = size * 0.5;

        painter.circle_filled(center, radius, Color32::from_rgb(36, 38, 46));
        painter.circle_stroke(center, radius, Stroke::new(1.0_f32, BORDER_FOCUS));

        match self.avatars.get(user_id) {
            Some(AvatarEntry::Ready(tex)) => {
                let inner_rect = rect.shrink(1.0);
                egui::Image::new(tex)
                    .rounding(Rounding::same(size * 0.5))
                    .paint_at(ui, inner_rect);
            }
            _ => {
                let initial = fallback_name
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string();
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    initial,
                    egui::FontId::proportional(size * 0.42),
                    TEXT_PRIMARY,
                );
            }
        }
    }

    fn spawn_token_validation(
        rt: &Handle,
        candidates: Vec<DetectedToken>,
        pending_pick: Arc<RwLock<Option<(usize, String, String)>>>,
        state: Arc<RwLock<ScanState>>,
    ) {
        rt.spawn(async move {
            let total = candidates.len();
            for (idx, det) in candidates.into_iter().enumerate() {
                if let Ok(c) = DiscordClient::new(&det.token, 0) {
                    if let Ok(me) = c.get_me().await {
                        let label = format!("Valid • {} (@{})", det.source, me.username);
                        let mut p = pending_pick.write().await;
                        *p = Some((idx, det.token, label));
                        let mut s = state.write().await;
                        s.push_log(format!(
                            "Auto-detected valid token from {} (@{}).",
                            det.source, me.username
                        ));
                        return;
                    }
                }
            }
            let mut p = pending_pick.write().await;
            *p = Some((
                0,
                String::new(),
                format!("Found {total} token(s), none valid"),
            ));
            let mut s = state.write().await;
            s.push_log(format!(
                "Checked {total} local token(s), but none passed /users/@me."
            ));
        });
    }

    fn refresh_detected_tokens(&mut self) {
        self.detected_tokens = find_system_tokens();
        self.selected_detected_idx = 0;
        if let Some(first) = self.detected_tokens.first() {
            self.token_input = first.token.clone();
            self.token_source_label = Some(format!(
                "Checking {} token(s)...",
                self.detected_tokens.len()
            ));
            Self::spawn_token_validation(
                &self.rt,
                self.detected_tokens.clone(),
                self.pending_token_pick.clone(),
                self.state.clone(),
            );
        } else {
            self.token_source_label = Some("No tokens found on system".into());
            let state = self.state.clone();
            self.rt.spawn(async move {
                let mut s = state.write().await;
                s.push_log("No Discord tokens found in local system storage.");
            });
        }
    }

    fn start_connect(&self) {
        let token = self.token_input.trim().to_string();
        if token.is_empty() {
            let state = self.state.clone();
            self.rt.spawn(async move {
                let mut s = state.write().await;
                s.connect_error = Some("Token cannot be empty.".to_string());
                s.push_log("Connect failed: token is empty.");
            });
            return;
        }

        let delay_ms = self.delay_ms_input;
        let state = self.state.clone();
        let client_slot = self.client.clone();

        self.rt.spawn(async move {
            {
                let s = state.read().await;
                if s.scanning || s.cleaning_all {
                    return;
                }
            }

            let new_client = match DiscordClient::new(&token, delay_ms) {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    let mut s = state.write().await;
                    s.connect_error = Some(e.clone());
                    s.push_log(format!("Invalid token: {e}"));
                    return;
                }
            };

            let me = match new_client.get_me().await {
                Ok(u) => u,
                Err(e) => {
                    let mut s = state.write().await;
                    s.connect_error = Some(e.clone());
                    s.push_log(format!("Connection failed: {e}"));
                    return;
                }
            };

            {
                let mut guard = client_slot.write().await;
                *guard = Some(new_client);
            }

            let mut s = state.write().await;
            *s = ScanState::new();
            s.connected = true;
            s.account = Some(me.clone());
            s.push_log(format!(
                "Connected as @{} ({}). Click Scan to start.",
                me.username, me.id
            ));
        });
    }

    fn start_scan(&self) {
        let token = self.token_input.trim().to_string();
        let extra_kw: Vec<String> = self
            .keywords_input
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let cfg = ScanConfig {
            limit: self.limit_input.clamp(1, 100),
            keywords: extra_kw,
            all_mine: self.all_mine,
            match_attachments: self.match_attachments,
            only_ignored: self.only_ignored,
        };
        let hours = self.hours_input;
        let delay_ms = self.delay_ms_input;
        let state = self.state.clone();
        let client_slot = self.client.clone();

        self.rt.spawn(async move {
            let client = {
                let s = state.read().await;
                if s.scanning || s.cleaning_all || !s.connected {
                    return;
                }
                drop(s);

                if !token.is_empty() {
                    if let Ok(c) = DiscordClient::new(&token, delay_ms) {
                        let arc_c = Arc::new(c);
                        let mut guard = client_slot.write().await;
                        *guard = Some(arc_c.clone());
                        Some(arc_c)
                    } else {
                        client_slot.read().await.clone()
                    }
                } else {
                    client_slot.read().await.clone()
                }
            };

            let Some(client) = client else {
                let mut s = state.write().await;
                s.push_log("Not connected. Click Connect first.");
                return;
            };

            {
                let mut s = state.write().await;
                let account = s.account.clone();
                let logs = std::mem::take(&mut s.logs);
                *s = ScanState::new();
                s.connected = true;
                s.scanning = true;
                s.account = account;
                s.logs = logs;
                s.push_log("Starting scan...");
            }

            run_background_scan(state, client, cfg, hours).await;
        });
    }

    fn start_clean_all(&self) {
        let state = self.state.clone();
        let client_slot = self.client.clone();
        self.rt.spawn(async move {
            let client = {
                let g = client_slot.read().await;
                g.clone()
            };
            if let Some(c) = client {
                run_clean_all(state, c).await;
            }
        });
    }

    fn trigger_clean_user(&self, user_id: String) {
        let state = self.state.clone();
        let client_slot = self.client.clone();
        self.rt.spawn(async move {
            let client = {
                let g = client_slot.read().await;
                g.clone()
            };
            if let Some(c) = client {
                clean_user_all(state, c, user_id).await;
            }
        });
    }

    fn trigger_unignore_only(&self, user_id: String) {
        let state = self.state.clone();
        let client_slot = self.client.clone();
        self.rt.spawn(async move {
            let client = {
                let g = client_slot.read().await;
                g.clone()
            };
            if let Some(c) = client {
                unignore_single_user(state, c, user_id).await;
            }
        });
    }

    fn trigger_delete_msg(&self, user_id: String, channel_id: String, message_id: String) {
        let state = self.state.clone();
        let client_slot = self.client.clone();
        self.rt.spawn(async move {
            let client = {
                let g = client_slot.read().await;
                g.clone()
            };
            if let Some(c) = client {
                delete_single_message(state, c, user_id, channel_id, message_id).await;
            }
        });
    }
}

fn stat_tile(ui: &mut egui::Ui, label: &str, value: usize) {
    egui::Frame::none()
        .fill(GLASS_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(value.to_string())
                        .size(19.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(RichText::new(label).size(11.0).color(TEXT_SECONDARY));
            });
        });
}

fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

fn subtle_pill(ui: &mut egui::Ui, text: &str, text_color: Color32) {
    egui::Frame::none()
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 12))
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(7.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(text_color));
        });
}

fn segmented_tab(ui: &mut egui::Ui, active: bool, label: &str) -> bool {
    let fill = if active {
        GLASS_SELECTED
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if active { TEXT_PRIMARY } else { TEXT_SECONDARY };
    let btn = egui::Button::new(RichText::new(label).size(11.5).color(text_col))
        .fill(fill)
        .stroke(if active {
            Stroke::new(1.0_f32, BORDER_FOCUS)
        } else {
            Stroke::NONE
        })
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(ui.available_width(), 24.0));
    ui.add(btn).clicked()
}

fn format_ts(raw: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        dt.format("%b %d, %H:%M UTC").to_string()
    } else {
        raw.to_string()
    }
}

impl eframe::App for CleanupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.paint_animated_blur_bg(ctx);
        self.drain_avatars(ctx);

        let picked = self
            .rt
            .block_on(async { self.pending_token_pick.write().await.take() });
        if let Some((idx, tok, label)) = picked {
            self.selected_detected_idx = idx;
            if !tok.is_empty() {
                self.token_input = tok;
            }
            self.token_source_label = Some(label);
        }

        let snapshot = self.rt.block_on(async { self.state.read().await.clone() });

        if let Some(acc) = &snapshot.account {
            self.ensure_avatar(&acc.id, acc.avatar.as_deref());
        }
        for u in &snapshot.users {
            self.ensure_avatar(&u.user_id, u.avatar.as_deref());
        }

        // Smooth 30fps ambient background animation
        ctx.request_repaint_after(Duration::from_millis(33));

        // Top frosted panel: Header + Controls + Stat Tiles
        egui::TopBottomPanel::top("top_panel")
            .frame(
                egui::Frame::none()
                    .fill(GLASS_PANEL)
                    .inner_margin(Margin::symmetric(16.0, 12.0))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                // Header row: title left, compact account pill right
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Discord Ignore Cleanup")
                                .size(18.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(
                                "Inspect ignored DMs, remove spam messages, restore contacts",
                            )
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(acc) = &snapshot.account {
                            let display = acc.global_name.as_deref().unwrap_or(&acc.username);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    egui::Frame::none()
                                        .fill(GLASS_CARD)
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .rounding(Rounding::same(18.0))
                                        .inner_margin(Margin::symmetric(10.0, 5.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                self.draw_avatar(ui, &acc.id, display, 28.0);
                                                ui.add_space(2.0);
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(display)
                                                            .strong()
                                                            .size(12.5)
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    ui.horizontal(|ui| {
                                                        status_dot(ui, STATUS_GREEN);
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "@{}",
                                                                acc.username
                                                            ))
                                                            .size(11.0)
                                                            .color(TEXT_SECONDARY),
                                                        );
                                                    });
                                                });
                                            });
                                        });
                                },
                            );
                        } else if snapshot.scanning {
                            subtle_pill(ui, "Connecting...", TEXT_PRIMARY);
                        } else {
                            subtle_pill(ui, "Offline", TEXT_SECONDARY);
                        }
                    });
                });

                ui.add_space(8.0);

                // Connection & Settings Glass Card
                egui::Frame::none()
                    .fill(GLASS_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Token").size(12.0).color(TEXT_SECONDARY));
                            let te = egui::TextEdit::singleline(&mut self.token_input)
                                .password(!self.show_token)
                                .desired_width(290.0)
                                .hint_text("Discord user token");
                            ui.add(te);

                            if ui
                                .button(if self.show_token { "Hide" } else { "Show" })
                                .clicked()
                            {
                                self.show_token = !self.show_token;
                            }

                            if ui.button("Auto-Fill").clicked() {
                                self.refresh_detected_tokens();
                            }

                            if self.detected_tokens.len() > 1 {
                                let current_label = self
                                    .detected_tokens
                                    .get(self.selected_detected_idx)
                                    .map(|t| t.source.as_str())
                                    .unwrap_or("Source");
                                egui::ComboBox::from_id_salt("detected_token_combo")
                                    .selected_text(current_label)
                                    .show_ui(ui, |ui| {
                                        for (idx, det) in self.detected_tokens.iter().enumerate() {
                                            if ui
                                                .selectable_value(
                                                    &mut self.selected_detected_idx,
                                                    idx,
                                                    &det.source,
                                                )
                                                .clicked()
                                            {
                                                self.token_input = det.token.clone();
                                                self.token_source_label =
                                                    Some(format!("Selected • {}", det.source));
                                            }
                                        }
                                    });
                            }

                            if let Some(lbl) = &self.token_source_label {
                                if lbl.starts_with("Valid") {
                                    status_dot(ui, STATUS_GREEN);
                                } else if lbl.starts_with("Found") || lbl.starts_with("No tokens") {
                                    status_dot(ui, STATUS_AMBER);
                                }
                                ui.label(RichText::new(lbl).size(11.5).color(TEXT_SECONDARY));
                            }
                        });

                        ui.add_space(2.0);

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Hours:").size(12.0).color(TEXT_SECONDARY));
                            ui.add(egui::DragValue::new(&mut self.hours_input).range(0..=87600));

                            ui.label(RichText::new("Delay ms:").size(12.0).color(TEXT_SECONDARY));
                            ui.add(
                                egui::DragValue::new(&mut self.delay_ms_input).range(200..=10000),
                            );

                            ui.label(RichText::new("Limit:").size(12.0).color(TEXT_SECONDARY));
                            ui.add(egui::DragValue::new(&mut self.limit_input).range(1..=100));

                            ui.label(RichText::new("Keywords:").size(12.0).color(TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.keywords_input)
                                    .desired_width(115.0)
                                    .hint_text("extra,terms"),
                            );

                            ui.checkbox(&mut self.all_mine, "All my msgs");
                            ui.checkbox(&mut self.match_attachments, "Attachments");
                            ui.checkbox(&mut self.only_ignored, "Only ignored");

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let busy = snapshot.scanning || snapshot.cleaning_all;
                                    let can_clean_all =
                                        snapshot.connected && !busy && !snapshot.users.is_empty();
                                    let can_scan = snapshot.connected && !busy;

                                    let clean_btn = egui::Button::new(
                                        RichText::new("Run Full Cleanup").strong().color(
                                            if can_clean_all {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_TERTIARY
                                            },
                                        ),
                                    )
                                    .rounding(Rounding::same(7.0));

                                    if ui.add_enabled(can_clean_all, clean_btn).clicked() {
                                        self.start_clean_all();
                                    }

                                    let scan_btn = egui::Button::new(
                                        RichText::new("Scan").strong().color(if can_scan {
                                            BG_BASE
                                        } else {
                                            TEXT_TERTIARY
                                        }),
                                    )
                                    .fill(if can_scan { ACCENT_WHITE } else { GLASS_CARD })
                                    .rounding(Rounding::same(7.0));

                                    if ui.add_enabled(can_scan, scan_btn).clicked() {
                                        self.start_scan();
                                    }

                                    let connect_btn = egui::Button::new(
                                        RichText::new("Connect").strong().color(if !busy {
                                            TEXT_PRIMARY
                                        } else {
                                            TEXT_TERTIARY
                                        }),
                                    )
                                    .rounding(Rounding::same(7.0));

                                    if ui.add_enabled(!busy, connect_btn).clicked() {
                                        self.start_connect();
                                    }
                                },
                            );
                        });
                    });

                ui.add_space(8.0);

                // Evenly aligned 5-column stat grid
                ui.columns(5, |cols| {
                    stat_tile(&mut cols[0], "Targets", snapshot.ignored_total);
                    stat_tile(&mut cols[1], "Scanned", snapshot.scanned_count);
                    stat_tile(&mut cols[2], "Spam Detected", snapshot.spam_total);
                    stat_tile(&mut cols[3], "Deleted", snapshot.deleted_count);
                    stat_tile(&mut cols[4], "Unignored", snapshot.unignored_count);
                });

                if snapshot.scanning && snapshot.ignored_total > 0 {
                    ui.add_space(6.0);
                    let frac = snapshot.scanned_count as f32 / snapshot.ignored_total as f32;
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .fill(ACCENT_BLUE)
                            .text(format!(
                                "Scanning {}/{} ({:.0}%)",
                                snapshot.scanned_count,
                                snapshot.ignored_total,
                                frac * 100.0
                            ))
                            .animate(true),
                    );
                } else if snapshot.cleaning_all {
                    ui.add_space(6.0);
                    ui.add(
                        egui::ProgressBar::new(1.0)
                            .fill(ACCENT_BLUE)
                            .text("Running full cleanup...")
                            .animate(true),
                    );
                }

                if let Some(err) = &snapshot.connect_error {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Error: {err}"))
                            .size(12.0)
                            .color(STATUS_RED),
                    );
                }
            });

        // Bottom frosted activity log
        egui::TopBottomPanel::bottom("log_panel")
            .resizable(true)
            .default_height(110.0)
            .frame(
                egui::Frame::none()
                    .fill(GLASS_PANEL)
                    .inner_margin(Margin::symmetric(16.0, 8.0))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Activity Log")
                            .size(11.5)
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            let state = self.state.clone();
                            self.rt.spawn(async move {
                                let mut s = state.write().await;
                                s.logs.clear();
                            });
                        }
                    });
                });
                ui.add_space(2.0);
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &snapshot.logs {
                            let col = if line.contains("Error")
                                || line.contains("Failed")
                                || line.contains("failed")
                            {
                                STATUS_RED
                            } else if line.contains("complete")
                                || line.contains("finished")
                                || line.contains("Auto-detected valid")
                            {
                                TEXT_PRIMARY
                            } else {
                                TEXT_SECONDARY
                            };
                            ui.label(RichText::new(line).monospace().size(11.0).color(col));
                        }
                    });
            });

        // Left frosted sidebar: search + 4-column segmented filter + user list
        egui::SidePanel::left("users_panel")
            .resizable(true)
            .default_width(340.0)
            .frame(
                egui::Frame::none()
                    .fill(GLASS_PANEL)
                    .inner_margin(Margin::symmetric(12.0, 12.0))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search username or ID..."),
                );

                ui.add_space(6.0);
                let total_cnt = snapshot.users.len();
                let spam_cnt = snapshot
                    .users
                    .iter()
                    .filter(|u| !u.messages.is_empty())
                    .count();
                let pending_cnt = snapshot
                    .users
                    .iter()
                    .filter(|u| !u.unignored || u.messages.iter().any(|m| !m.deleted))
                    .count();
                let done_cnt = snapshot
                    .users
                    .iter()
                    .filter(|u| u.unignored && u.messages.iter().all(|m| m.deleted))
                    .count();

                // Single-row Apple-style segmented control (never wraps, never white-on-white)
                egui::Frame::none()
                    .fill(GLASS_INPUT)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::same(3.0))
                    .show(ui, |ui| {
                        ui.columns(4, |cols| {
                            if segmented_tab(
                                &mut cols[0],
                                self.filter_mode == FilterMode::All,
                                &format!("All ({total_cnt})"),
                            ) {
                                self.filter_mode = FilterMode::All;
                            }
                            if segmented_tab(
                                &mut cols[1],
                                self.filter_mode == FilterMode::WithSpam,
                                &format!("Spam ({spam_cnt})"),
                            ) {
                                self.filter_mode = FilterMode::WithSpam;
                            }
                            if segmented_tab(
                                &mut cols[2],
                                self.filter_mode == FilterMode::Pending,
                                &format!("Pending ({pending_cnt})"),
                            ) {
                                self.filter_mode = FilterMode::Pending;
                            }
                            if segmented_tab(
                                &mut cols[3],
                                self.filter_mode == FilterMode::Cleaned,
                                &format!("Done ({done_cnt})"),
                            ) {
                                self.filter_mode = FilterMode::Cleaned;
                            }
                        });
                    });

                ui.add_space(6.0);

                let q = self.search_query.trim().to_lowercase();
                let filtered: Vec<&IgnoredUserEntry> = snapshot
                    .users
                    .iter()
                    .filter(|u| {
                        let matches_q = q.is_empty()
                            || u.username.to_lowercase().contains(&q)
                            || u.user_id.contains(&q)
                            || u.global_name
                                .as_deref()
                                .map(|g| g.to_lowercase().contains(&q))
                                .unwrap_or(false);
                        if !matches_q {
                            return false;
                        }
                        let remaining_spam = u.messages.iter().filter(|m| !m.deleted).count();
                        match self.filter_mode {
                            FilterMode::All => true,
                            FilterMode::WithSpam => !u.messages.is_empty(),
                            FilterMode::Pending => !u.unignored || remaining_spam > 0,
                            FilterMode::Cleaned => u.unignored && remaining_spam == 0,
                        }
                    })
                    .collect();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for u in filtered {
                        let is_selected =
                            self.selected_user_id.as_deref() == Some(u.user_id.as_str());
                        let remaining_spam = u.messages.iter().filter(|m| !m.deleted).count();
                        let display = u.global_name.as_deref().unwrap_or(&u.username);

                        let card_fill = if is_selected {
                            GLASS_SELECTED
                        } else {
                            GLASS_CARD
                        };
                        let card_stroke = if is_selected {
                            Stroke::new(1.0_f32, BORDER_FOCUS)
                        } else {
                            Stroke::new(1.0_f32, BORDER_SUBTLE)
                        };

                        let resp = egui::Frame::none()
                            .fill(card_fill)
                            .stroke(card_stroke)
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    self.draw_avatar(ui, &u.user_id, display, 32.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(display)
                                                .strong()
                                                .size(13.0)
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(format!("@{}", u.username))
                                                .size(11.0)
                                                .color(TEXT_SECONDARY),
                                        );
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if u.error.is_some() {
                                                status_dot(ui, STATUS_RED);
                                                subtle_pill(ui, "Error", TEXT_SECONDARY);
                                            } else if u.unignored && remaining_spam == 0 {
                                                status_dot(ui, STATUS_GREEN);
                                                subtle_pill(ui, "Done", TEXT_SECONDARY);
                                            } else if remaining_spam > 0 {
                                                status_dot(ui, STATUS_RED);
                                                subtle_pill(
                                                    ui,
                                                    &format!("{remaining_spam} spam"),
                                                    TEXT_PRIMARY,
                                                );
                                            } else {
                                                status_dot(ui, STATUS_AMBER);
                                                subtle_pill(ui, "Ignored", TEXT_SECONDARY);
                                            }
                                        },
                                    );
                                });
                            })
                            .response
                            .interact(egui::Sense::click());

                        if resp.clicked() {
                            self.selected_user_id = Some(u.user_id.clone());
                        }
                        ui.add_space(4.0);
                    }
                });
            });

        // Right detail pane
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(16.0, 14.0)),
            )
            .show(ctx, |ui| {
                let selected = self
                    .selected_user_id
                    .as_deref()
                    .and_then(|id| snapshot.users.iter().find(|u| u.user_id == id));

                let Some(user) = selected else {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(60.0);
                            if snapshot.users.is_empty() {
                                let hint = if snapshot.connected {
                                    "Click Scan to inspect DMs and ignored accounts"
                                } else {
                                    "Click Connect, then Scan to inspect accounts"
                                };
                                ui.label(RichText::new(hint).size(15.0).color(TEXT_SECONDARY));
                            } else {
                                ui.label(
                                    RichText::new("Select an account from the sidebar")
                                        .size(15.0)
                                        .color(TEXT_SECONDARY),
                                );
                            }
                        });
                    });
                    return;
                };

                let display = user.global_name.as_deref().unwrap_or(&user.username);
                let remaining_spam = user.messages.iter().filter(|m| !m.deleted).count();

                // Hero user glass card
                egui::Frame::none()
                    .fill(GLASS_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::symmetric(14.0, 12.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            self.draw_avatar(ui, &user.user_id, display, 46.0);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(display)
                                            .size(16.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    if user.is_ignored {
                                        if user.unignored {
                                            status_dot(ui, STATUS_GREEN);
                                            subtle_pill(ui, "Unignored", TEXT_SECONDARY);
                                        } else {
                                            status_dot(ui, STATUS_AMBER);
                                            subtle_pill(ui, "Ignored", TEXT_SECONDARY);
                                        }
                                    } else {
                                        status_dot(ui, ACCENT_BLUE);
                                        subtle_pill(ui, "Open DM", TEXT_SECONDARY);
                                    }
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "@{}  •  {}",
                                        user.username, user.user_id
                                    ))
                                    .size(11.5)
                                    .color(TEXT_SECONDARY),
                                );
                            });

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Copy ID").clicked() {
                                        ctx.copy_text(user.user_id.clone());
                                    }

                                    let can_clean = (user.is_ignored && !user.unignored) || remaining_spam > 0;
                                    let btn_label = if user.is_ignored {
                                        "Delete All & Unignore"
                                    } else {
                                        "Delete All Spam"
                                    };
                                    let clean_btn = egui::Button::new(
                                        RichText::new(btn_label).strong().color(
                                            if can_clean {
                                                BG_BASE
                                            } else {
                                                TEXT_TERTIARY
                                            },
                                        ),
                                    )
                                    .fill(if can_clean { ACCENT_WHITE } else { GLASS_CARD })
                                    .rounding(Rounding::same(7.0));

                                    if ui.add_enabled(can_clean, clean_btn).clicked() {
                                        self.trigger_clean_user(user.user_id.clone());
                                    }

                                    if user.is_ignored
                                        && ui
                                            .add_enabled(
                                                !user.unignored,
                                                egui::Button::new("Unignore Only"),
                                            )
                                            .clicked()
                                    {
                                        self.trigger_unignore_only(user.user_id.clone());
                                    }
                                },
                            );
                        });
                    });

                if let Some(err) = &user.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("Scan error: {err}")).color(STATUS_RED));
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("Detected Messages ({})", user.messages.len()))
                        .size(12.0)
                        .strong()
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(4.0);

                if user.messages.is_empty() {
                    egui::Frame::none()
                        .fill(GLASS_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(14.0, 14.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("No matching spam messages detected in this DM.")
                                    .color(TEXT_SECONDARY),
                            );
                        });
                    return;
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for msg in &user.messages {
                        let lower = msg.content.to_lowercase();
                        let has_link = lower.contains("http://")
                            || lower.contains("https://")
                            || lower.contains("discord.gg");
                        let has_att = !msg.attachments.is_empty();

                        egui::Frame::none()
                            .fill(GLASS_CARD)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::symmetric(12.0, 10.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format_ts(&msg.timestamp))
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                    if has_link {
                                        subtle_pill(ui, "Link", TEXT_SECONDARY);
                                    }
                                    if has_att {
                                        subtle_pill(ui, "Attachment", TEXT_SECONDARY);
                                    }
                                    if !has_link && !has_att {
                                        subtle_pill(ui, "Keyword", TEXT_SECONDARY);
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if msg.deleted {
                                                status_dot(ui, STATUS_GREEN);
                                                subtle_pill(ui, "Deleted", TEXT_SECONDARY);
                                            } else if let Some(ch_id) = &user.channel_id {
                                                if ui.button("Delete").clicked() {
                                                    self.trigger_delete_msg(
                                                        user.user_id.clone(),
                                                        ch_id.clone(),
                                                        msg.id.clone(),
                                                    );
                                                }
                                            }
                                        },
                                    );
                                });

                                ui.add_space(4.0);
                                if !msg.content.is_empty() {
                                    ui.label(
                                        RichText::new(&msg.content)
                                            .size(13.0)
                                            .color(TEXT_PRIMARY),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("(no text content)")
                                            .italics()
                                            .size(12.0)
                                            .color(TEXT_TERTIARY),
                                    );
                                }

                                if !msg.attachments.is_empty() {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for att in &msg.attachments {
                                            subtle_pill(ui, att, TEXT_SECONDARY);
                                        }
                                    });
                                }
                            });
                        ui.add_space(6.0);
                    }
                });
            });
    }
}
