//! The user card: who a chatter is, moderation buttons and their recent
//! messages in the channel.
//!
//! Ported from `src/widgets/dialogs/UserInfoPopup.cpp` (with its
//! `TimeoutWidget`) and the helpers it uses: `formatLongFriendlyDuration`,
//! `localizeNumbers`, `LiveIndicator` and `IvrApi::getSubage`.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};

use chatterino_core::format_time::long_friendly_duration;
use chatterino_core::highlights::BlacklistUser;
use chatterino_core::layout::SplitId;
use chatterino_core::user_data::{UserDataStore, notes_preview};
use chatterino_core::{Channel, ChatState, Message, MessageKind};
use chatterino_helix::Helix;
use chatterino_helix::User;
use chatterino_providers::ivr::{self, Subage};
use chatterino_providers::pronouns::Pronouns;
use chatterino_providers::seventv;
use chatterino_settings::{TimeoutButton, keys};
use chrono::{DateTime, Local, Utc};
use eframe::egui::{self, Color32, RichText, vec2};
use tokio::runtime::Handle;

use crate::chat_view::{ChatAction, ChatView};
use crate::emotes::Badges;
use crate::images::ImageStore;
use crate::user_notes::{NotesDialog, NotesResult};

const TEXT_UNAVAILABLE: &str = "(not available)";
const TEXT_UNSPECIFIED: &str = "(unspecified)";
const TEXT_LOADING: &str = "(loading...)";
/// `/misc/scrollback/usercardLimit`'s minimum size for the message list.
const MESSAGES_MIN_SIZE: egui::Vec2 = vec2(400.0, 275.0);
const AVATAR_SIZE: f32 = 100.0;
/// Card views draw their messages with split IDs counted down from here,
/// so they never share a layout cache with a real split.
const VIEW_ID_BASE: u64 = u64::MAX / 2;

/// What a card asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardAction {
    /// Run a command in the card's channel as if typed there, e.g.
    /// `/timeout name 600`.
    Command { channel: String, text: String },
    /// `SplitInput::setWhisperTarget`.
    Whisper { split: SplitId, user: String },
    /// "Open channel in a new popup window" in the avatar's menu.
    OpenChannelInPopup(String),
    /// "Open channel in a new tab" in the avatar's menu.
    OpenChannelInTab(String),
    /// "Ignore highlights" toggled.
    IgnoreHighlights { user: String, ignore: bool },
    /// A block or unblock went through.
    Blocked {
        id: String,
        login: String,
        blocked: bool,
    },
    /// A line for the channel the card was opened from.
    SystemMessage { channel: String, text: String },
    /// A click in the card's message list.
    Chat { split: SplitId, action: ChatAction },
    /// OK in the notes editor (`UserDataController::setUserNotes`).
    SetNotes { user_id: String, notes: String },
}

/// What the app knows that the cards need each frame.
pub struct CardEnv<'a> {
    pub state: &'a ChatState,
    pub my_login: Option<&'a str>,
    pub timeout_buttons: &'a [TimeoutButton],
    /// `/behaviour/autoCloseUserPopup`
    pub auto_close: bool,
    pub blacklist: &'a [BlacklistUser],
    pub blocked_user_ids: &'a HashSet<String>,
    /// Notes (and colors) by user ID.
    pub user_data: &'a UserDataStore,
    /// Streamer mode is on and `/streamerMode/hideUserNotes` is set.
    pub hide_notes: bool,
    /// Streamer mode is on and `/streamerMode/hideUsercardAvatars` is set:
    /// the streamer mode picture is shown instead (`loadCurrentAvatar`).
    pub hide_avatar: bool,
    /// `/misc/showPronouns`
    pub show_pronouns: bool,
    /// `/misc/displaySevenTVAnimatedProfile`
    pub show_seventv_avatar: bool,
    /// Technorino `/misc/stvUsercardButton`: the "7TV User" button.
    pub seventv_button: bool,
    /// `/misc/logsUrl`, for the Logs button (see [`logs_url`]).
    pub logs_url: &'a str,
    /// `/appearance/messages/hideSimilar` (`MessageLayout` hides them in
    /// every view).
    pub hide_similar: bool,
}

/// The logs page for `user` in `channel` (Technorino's Logs button and
/// `/logs`), from the `/misc/logsUrl` template with `{channel}` and
/// `{user}`; an empty template means [`keys::DEFAULT_LOGS_URL`].
pub fn logs_url(template: &str, channel: &str, user: &str) -> String {
    let template = if template.trim().is_empty() {
        keys::DEFAULT_LOGS_URL
    } else {
        template.trim()
    };
    let encode = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    template
        .replace("{channel}", &encode(channel))
        .replace("{user}", &encode(user))
}

enum Loaded {
    User(Option<User>),
    Followers(u64),
    Live(Option<u64>),
    Followage(String),
    Subage(Subage),
    Block {
        blocked: bool,
        ok: bool,
    },
    /// `None`: unspecified, or the lookup failed.
    Pronouns(Option<String>),
    /// `loadSevenTVAvatar`.
    SeventvAvatar(String),
    /// The user's 7TV ID, from the same request (Technorino).
    SeventvId(String),
    /// Technorino's roles line (IVR), e.g. `"Partner "`.
    Roles(String),
}

struct Card {
    id: u64,
    split: SplitId,
    /// `userName_`: the login (or display name) it was opened for.
    user_name: String,
    user_id: String,
    /// `underlyingChannel_`: where its messages come from.
    channel: String,
    title: String,
    name: String,
    localized_name: Option<String>,
    /// The ID label and what its copy button copies.
    id_label: (String, String),
    avatar: Option<String>,
    /// The user's 7TV avatar, when it differs from the Twitch one. It is
    /// shown first and `show_twitch_avatar` switches back.
    seventv_avatar: Option<String>,
    show_twitch_avatar: bool,
    /// `seventvUserID_`: shows the "7TV User" button.
    seventv_user_id: Option<String>,
    /// Technorino's roles line (`rolesLabel`).
    roles: Option<String>,
    followers: String,
    created: String,
    created_tooltip: Option<String>,
    followage: Option<(String, String)>,
    subage: Option<String>,
    live_viewers: Option<u64>,
    /// The "Pronouns: ..." line, when `/misc/showPronouns` is on.
    pronouns: Option<String>,
    notes_dialog: Option<NotesDialog>,
    notes_cache: egui_commonmark::CommonMarkCache,
    /// The user loaded, so Block and Ignore highlights can be used.
    loaded: bool,
    blocked: bool,
    block_busy: bool,
    confirm_block: bool,
    pinned: bool,
    open: bool,
    /// Its own window (`UserInfoPopup` is a top-level window in C++).
    window: crate::popup_viewport::DialogWindow,
    /// The user's older messages, found in the channel's scrollback on
    /// disk.
    cold: ColdMatches,
}

/// A user's messages among those a channel keeps on disk. They are
/// looked for once, when the card opens; after that only the messages
/// that go to disk since are checked.
#[derive(Default)]
struct ColdMatches {
    /// What was searched: the channel's list, and how many changes to
    /// its messages on disk (timeouts grey them out) `found` has.
    searched: Option<(u64, u64)>,
    /// Messages on disk numbered below this were looked at.
    end: u64,
    /// Each with its number on disk.
    found: Vec<(u64, std::sync::Arc<Message>)>,
}

impl ColdMatches {
    fn update(&mut self, source: &Channel, user: &str) {
        let log = source.message_log();
        let key = (log.channel, source.cold().changes());
        match self.searched {
            Some((channel, _)) if channel == log.channel => {
                if self.searched != Some(key) {
                    for (n, m) in &mut self.found {
                        source.cold().apply_changes(*n, m);
                    }
                }
            }
            _ => {
                self.end = log.cold_first;
                self.found.clear();
            }
        }
        self.searched = Some(key);
        if self.found.first().is_some_and(|(n, _)| *n < log.cold_first) {
            self.found.retain(|(n, _)| *n >= log.cold_first);
        }
        if self.end < log.cold_end {
            let found = &mut self.found;
            source
                .cold()
                .for_each(self.end.max(log.cold_first)..log.cold_end, &mut |n, m| {
                    if is_users_message(user, m) {
                        found.push((n, m.clone()));
                    }
                });
            self.end = log.cold_end;
        }
    }
}

pub struct UserCards {
    runtime: Handle,
    http: reqwest::Client,
    helix: Helix,
    ctx: egui::Context,
    tx: Sender<(u64, Loaded)>,
    rx: Receiver<(u64, Loaded)>,
    cards: Vec<Card>,
    next_id: u64,
    view: ChatView,
    pronouns: Pronouns,
}

impl UserCards {
    pub fn new(runtime: Handle, http: reqwest::Client, helix: Helix, ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Self {
            runtime,
            http,
            helix,
            ctx,
            tx,
            rx,
            cards: Vec::new(),
            next_id: 0,
            view: ChatView::default(),
            pronouns: Pronouns::default(),
        }
    }

    pub fn set_badge_options(&mut self, options: crate::chat_view::BadgeOptions) {
        self.view.set_badge_options(options);
    }

    pub fn set_header_options(&mut self, options: crate::chat_view::HeaderOptions) {
        self.view.set_header_options(options);
    }

    pub fn set_hidden_messages(&mut self, hidden: crate::chat_view::HiddenMessages) {
        self.view.set_hidden_messages(hidden);
    }

    /// `ChannelView::showUserInfoPopup` and `UserInfoPopup::setData`:
    /// `name` may be `id:<user id>`.
    pub fn open(&mut self, name: &str, channel: &str, split: SplitId, env: &CardEnv) {
        let id = self.next_id;
        self.next_id += 1;
        let (user_name, user_id) = match name.strip_prefix("id:") {
            Some(user_id) => (String::new(), user_id.to_owned()),
            None => (name.to_owned(), String::new()),
        };
        // QPoint offset(width / 3, height / 5) from the cursor, on the
        // screen: the card can open from any window.
        self.cards.push(Card {
            id,
            split,
            user_name: user_name.clone(),
            user_id: user_id.clone(),
            channel: channel.to_owned(),
            title: format!("{name}'s Usercard - #{channel}"),
            name: name.to_owned(),
            localized_name: None,
            id_label: (String::new(), String::new()),
            avatar: None,
            seventv_avatar: None,
            seventv_user_id: None,
            roles: None,
            show_twitch_avatar: false,
            followers: "Followers: ".to_owned(),
            created: "Created: ".to_owned(),
            created_tooltip: None,
            followage: None,
            subage: None,
            live_viewers: None,
            pronouns: env
                .show_pronouns
                .then(|| format!("Pronouns: {TEXT_LOADING}")),
            notes_dialog: None,
            notes_cache: Default::default(),
            loaded: false,
            blocked: false,
            block_busy: false,
            confirm_block: false,
            pinned: false,
            open: true,
            window: crate::popup_viewport::DialogWindow::at_cursor(&self.ctx, vec2(140.0, 100.0)),
            cold: ColdMatches::default(),
        });
        self.fetch_user(id, user_name, user_id, env);
    }

    /// `updateUserData`: the user, then everything that needs their ID.
    fn fetch_user(&self, card: u64, user_name: String, user_id: String, env: &CardEnv) {
        let channel = self
            .cards
            .iter()
            .find(|c| c.id == card)
            .map(|c| c.channel.clone())
            .unwrap_or_default();
        let room = env.state.channel(&channel);
        let room_id = room.and_then(|c| c.room_state.room_id.clone());
        let is_twitch_channel = room.is_some() && !channel.starts_with('/');
        // Followage needs the broadcaster's or a moderator's token.
        let can_see_followage = room.is_some_and(|c| {
            c.is_mod
                || env
                    .my_login
                    .is_some_and(|l| l.eq_ignore_ascii_case(&c.name))
        });
        let (helix, http, tx, ctx) = (
            self.helix.clone(),
            self.http.clone(),
            self.tx.clone(),
            self.ctx.clone(),
        );
        let pronouns = env.show_pronouns.then(|| self.pronouns.clone());
        let seventv_avatar = env.show_seventv_avatar;
        self.runtime.spawn(async move {
            let send = |loaded| {
                let _ = tx.send((card, loaded));
                ctx.request_repaint();
            };
            let user = if user_id.is_empty() {
                helix.get_user_by_name(&user_name).await
            } else {
                helix.get_user_by_id(&user_id).await
            };
            let user = match user {
                Ok(user) => user,
                Err(err) => {
                    tracing::warn!("user card: could not load {user_name}{user_id}: {err:?}");
                    send(Loaded::User(None));
                    return;
                }
            };
            send(Loaded::User(Some(user.clone())));

            if seventv_avatar {
                match seventv::fetch_profile(&http, &user.id).await {
                    Ok(profile) => {
                        if !profile.id.is_empty() {
                            send(Loaded::SeventvId(profile.id));
                        }
                        if let Some(url) = profile.avatar_url
                            && url != user.profile_image_url
                        {
                            send(Loaded::SeventvAvatar(url));
                        }
                    }
                    Err(err) => tracing::warn!("Error fetching 7TV profile picture: {err:?}"),
                }
            }

            // Technorino: the roles line, from IVR. In parallel, so a slow IVR
            // doesn't hold up the rest of the card.
            {
                let (http, tx, ctx, login) =
                    (http.clone(), tx.clone(), ctx.clone(), user.login.clone());
                tokio::spawn(async move {
                    match ivr::get_user_roles(&http, &login).await {
                        Ok(roles) => {
                            let _ = tx.send((card, Loaded::Roles(roles.label())));
                            ctx.request_repaint();
                        }
                        Err(err) => tracing::warn!("Error getting roles: {err:?}"),
                    }
                });
            }

            if let Some(pronouns) = pronouns {
                let result = pronouns.get_user_pronouns(&http, &user.login).await;
                if result.is_err() {
                    tracing::warn!("Error getting pronouns");
                }
                send(Loaded::Pronouns(result.ok().flatten()));
            }

            match helix.get_channel_followers(&user.id, None).await {
                Ok(f) => send(Loaded::Followers(f.total)),
                Err(err) => tracing::warn!("Error getting followers: {err:?}"),
            }
            match helix.get_stream_by_id(&user.id).await {
                Ok(stream) => send(Loaded::Live(stream.map(|s| s.viewer_count))),
                Err(_) => tracing::warn!("Failed to get stream for user ID {}", user.id),
            }
            if is_twitch_channel {
                let name = if user_name.is_empty() {
                    &user.login
                } else {
                    &user_name
                };
                if let Ok(subage) = ivr::get_subage(&http, name, &channel).await {
                    send(Loaded::Subage(subage));
                }
                if can_see_followage && let Some(room_id) = room_id {
                    match helix.get_channel_followers(&room_id, Some(&user.id)).await {
                        Ok(f) => {
                            if let Some(follower) = f.specified_follower {
                                send(Loaded::Followage(follower.followed_at));
                            }
                        }
                        Err(err) => tracing::warn!("Error getting follow age: {err:?}"),
                    }
                }
            }
        });
    }

    fn set_blocked(&self, card: &Card, block: bool) {
        let (helix, tx, ctx, id) = (
            self.helix.clone(),
            self.tx.clone(),
            self.ctx.clone(),
            card.id,
        );
        let user_id = card.user_id.clone();
        self.runtime.spawn(async move {
            let result = if block {
                helix.block_user(&user_id).await
            } else {
                helix.unblock_user(&user_id).await
            };
            let _ = tx.send((
                id,
                Loaded::Block {
                    blocked: block,
                    ok: result.is_ok(),
                },
            ));
            ctx.request_repaint();
        });
    }

    /// Applies finished requests. Call once per frame.
    fn poll(&mut self, env: &CardEnv, actions: &mut Vec<CardAction>) {
        while let Ok((id, loaded)) = self.rx.try_recv() {
            let Some(card) = self.cards.iter_mut().find(|c| c.id == id) else {
                continue;
            };
            match loaded {
                Loaded::User(None) => {
                    // onUserFetchFailed: this can occur when the account
                    // doesn't exist.
                    card.followers = format!("Followers: {TEXT_UNAVAILABLE}");
                    card.created = format!("Created: {TEXT_UNAVAILABLE}");
                    card.name = card.user_name.clone();
                    card.id_label = (
                        format!("ID {TEXT_UNAVAILABLE}"),
                        TEXT_UNAVAILABLE.to_owned(),
                    );
                }
                Loaded::User(Some(user)) => apply_user(card, &user, env),
                Loaded::Followers(total) => {
                    card.followers = format!("Followers: {}", localize_number(total));
                }
                Loaded::Live(viewers) => card.live_viewers = viewers,
                Loaded::Followage(at) => {
                    if let Some((date, ago)) = date_and_age(&at) {
                        card.followage = Some((format!("❤ Following since {date}"), ago));
                    }
                }
                Loaded::Subage(subage) => card.subage = subage.label(),
                Loaded::Pronouns(pronouns) => {
                    if card.pronouns.is_some() {
                        let text = pronouns.as_deref().unwrap_or(TEXT_UNSPECIFIED);
                        card.pronouns = Some(format!("Pronouns: {text}"));
                    }
                }
                Loaded::SeventvAvatar(url) => {
                    card.seventv_avatar = Some(url);
                    card.show_twitch_avatar = false;
                }
                Loaded::SeventvId(id) => card.seventv_user_id = Some(id),
                Loaded::Roles(roles) => {
                    card.roles = (!roles.trim().is_empty()).then(|| roles.trim_end().to_owned());
                }
                Loaded::Block { blocked, ok } => {
                    card.block_busy = false;
                    let user = &card.user_name;
                    let text = match (blocked, ok) {
                        (true, true) => format!("You successfully blocked user {user}"),
                        (false, true) => format!("You successfully unblocked user {user}"),
                        (true, false) => {
                            format!("User {user} couldn't be blocked, an unknown error occurred!")
                        }
                        (false, false) => {
                            format!("User {user} couldn't be unblocked, an unknown error occurred!")
                        }
                    };
                    if ok {
                        card.blocked = blocked;
                        actions.push(CardAction::Blocked {
                            id: card.user_id.clone(),
                            login: card.user_name.clone(),
                            blocked,
                        });
                    } else {
                        card.blocked = !blocked;
                    }
                    actions.push(CardAction::SystemMessage {
                        channel: card.channel.clone(),
                        text,
                    });
                }
            }
        }
    }

    /// Draws every open card.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        env: &CardEnv,
        images: &mut ImageStore,
        badges: &Badges,
        badge_generation: u64,
    ) -> Vec<CardAction> {
        let mut actions = Vec::new();
        self.poll(env, &mut actions);
        let mut block_changes = Vec::new();
        for card in &mut self.cards {
            let mut open = card.open;
            let mut window = std::mem::take(&mut card.window);
            let title = card.title.clone();
            let shown = crate::popup_viewport::show(
                ctx,
                ("usercard", card.id),
                &title,
                egui::vec2(420.0, 600.0),
                egui::vec2(300.0, 250.0),
                &mut window,
                |ui| {
                    card_ui(
                        ui,
                        card,
                        env,
                        images,
                        badges,
                        badge_generation,
                        &mut self.view,
                        &mut actions,
                        &mut block_changes,
                    );
                },
            );
            card.window = window;
            // The notes editor, in a window of its own.
            let editing_notes = card.notes_dialog.is_some();
            if let Some(dialog) = &mut card.notes_dialog {
                match dialog.show(ctx, egui::Id::unique(("usernotes", card.id))) {
                    NotesResult::Open => {}
                    NotesResult::Save(notes) => {
                        actions.push(CardAction::SetNotes {
                            user_id: card.user_id.clone(),
                            notes,
                        });
                        card.notes_dialog = None;
                    }
                    NotesResult::Cancel => card.notes_dialog = None,
                }
            }
            // Escape goes to the notes editor or the block confirmation
            // first.
            if shown.close_requested || (shown.escape && !editing_notes && !card.confirm_block) {
                open = false;
            }
            // The "Automatically close usercard when it loses focus" setting.
            if env.auto_close
                && !card.pinned
                && !card.confirm_block
                && !editing_notes
                && shown.focus_lost
            {
                open = false;
            }
            card.open = open;
        }
        for (id, block) in block_changes {
            if let Some(card) = self.cards.iter().find(|c| c.id == id) {
                self.set_blocked(card, block);
            }
        }
        self.cards.retain(|c| c.open);
        actions
    }
}

/// `onUserFetched`.
fn apply_user(card: &mut Card, user: &User, env: &CardEnv) {
    if card.user_name.is_empty() {
        card.user_name = user.login.clone();
        card.name = user.login.clone();
    }
    card.user_id = user.id.clone();
    card.avatar = Some(user.profile_image_url.clone()).filter(|u| !u.is_empty());
    // A localized display name gets its own copyable label.
    if user.display_name.to_lowercase() != user.login {
        card.localized_name = Some(user.display_name.clone());
    } else {
        card.name = user.display_name.clone();
    }
    card.title = format!("{}'s Usercard - #{}", user.display_name, card.channel);
    match date_and_age(&user.created_at) {
        Some((date, ago)) => {
            card.created = format!("Created: {date}");
            card.created_tooltip = Some(ago);
        }
        None => card.created = "Created: ".to_owned(),
    }
    card.id_label = (format!("ID: {}", user.id), user.id.clone());
    card.blocked = env.blocked_user_ids.contains(&user.id);
    card.loaded = true;
}

/// A Helix timestamp as a local ISO date, and how long ago it was.
fn date_and_age(timestamp: &str) -> Option<(String, String)> {
    let at = DateTime::parse_from_rfc3339(timestamp)
        .ok()?
        .with_timezone(&Utc);
    let date = at.with_timezone(&Local).format("%Y-%m-%d").to_string();
    Some((
        date,
        format!("{} ago", long_friendly_duration(at, Utc::now())),
    ))
}

/// `localizeNumbers` with an English locale: `12,345`.
pub fn localize_number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `calculateTimeoutDuration`: the button's amount in seconds.
pub fn timeout_seconds(button: &TimeoutButton) -> i64 {
    let unit = match button.unit.as_str() {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        "w" => 604_800,
        _ => 0,
    };
    i64::from(button.amount) * unit
}

/// `checkMessageUserName`: the user's own messages, and system lines that
/// start with their name (subscriptions, timeouts).
fn is_users_message(user: &str, msg: &Message) -> bool {
    if msg.rare.whisper_to.is_some() || user.is_empty() {
        return false;
    }
    match msg.kind {
        MessageKind::Chat => msg
            .sender
            .login
            .as_deref()
            .is_some_and(|l| l.eq_ignore_ascii_case(user)),
        MessageKind::System => msg
            .text
            .split(' ')
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case(user)),
    }
}

/// `addCopyableLabel`: a label with a copy button after it.
fn copyable(ui: &mut egui::Ui, text: RichText, copy: &str, tooltip: &str) {
    ui.label(text);
    if ui
        .add(egui::Button::new(RichText::new("📋").small()).frame(false))
        .on_hover_text(tooltip)
        .clicked()
    {
        ui.ctx().copy_text(copy.to_owned());
    }
}

#[allow(clippy::too_many_arguments)]
fn card_ui(
    ui: &mut egui::Ui,
    card: &mut Card,
    env: &CardEnv,
    images: &mut ImageStore,
    badges: &Badges,
    badge_generation: u64,
    view: &mut ChatView,
    actions: &mut Vec<CardAction>,
    block_changes: &mut Vec<(u64, bool)>,
) {
    let channel = env.state.channel(&card.channel);
    let is_myself = env
        .my_login
        .is_some_and(|l| l.eq_ignore_ascii_case(&card.user_name));
    let is_broadcaster = env
        .my_login
        .is_some_and(|l| l.eq_ignore_ascii_case(&card.channel));
    let has_mod_rights = is_broadcaster || channel.is_some_and(|c| c.is_mod);
    let command = |text: String| CardAction::Command {
        channel: card.channel.clone(),
        text,
    };

    // First line: avatar, names, ID, follower count and dates.
    ui.horizontal(|ui| {
        let shown = match &card.seventv_avatar {
            Some(url) if !card.show_twitch_avatar => Some(url.clone()),
            _ => card.avatar.clone(),
        };
        let avatar = ui
            .vertical(|ui| {
                let (rect, avatar) =
                    ui.allocate_exact_size(vec2(AVATAR_SIZE, AVATAR_SIZE), egui::Sense::click());
                // An animated 7TV avatar plays like in a QMovie, waking
                // the card when its next frame is due.
                let mut movie = images.movie();
                if env.hide_avatar {
                    egui::Image::new(egui::include_image!("../../../resources/streamerMode.png"))
                        .paint_at(ui, rect);
                } else if let Some(img) = shown.as_deref().and_then(|u| images.get(u)) {
                    ui.painter().image(
                        movie.frame(img),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    movie.schedule(ui.ctx());
                }
                // `switchAvatars`: only when 7TV has its own picture.
                if card.seventv_avatar.is_some() && !env.hide_avatar {
                    let text = if card.show_twitch_avatar {
                        "Show 7TV"
                    } else {
                        "Show Twitch"
                    };
                    if ui.small_button(text).clicked() {
                        card.show_twitch_avatar = !card.show_twitch_avatar;
                    }
                }
                avatar
            })
            .inner;
        if avatar.clicked() {
            open_url(&format!(
                "https://www.twitch.tv/{}",
                card.user_name.to_lowercase()
            ));
        }
        // No menu without an avatar (an invalid user's card).
        if shown.is_some() {
            avatar.context_menu(|ui| {
                let url = shown.clone().unwrap_or_default();
                if ui.button("Open avatar in browser").clicked() {
                    open_url(&url);
                    ui.close();
                }
                if ui.button("Copy avatar link").clicked() {
                    ui.ctx().copy_text(url);
                    ui.close();
                }
                if ui.button("Open channel in a new popup window").clicked() {
                    actions.push(CardAction::OpenChannelInPopup(
                        card.user_name.to_lowercase(),
                    ));
                    ui.close();
                }
                if ui.button("Open channel in a new tab").clicked() {
                    actions.push(CardAction::OpenChannelInTab(card.user_name.to_lowercase()));
                    ui.close();
                }
            });
        }

        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                copyable(
                    ui,
                    RichText::new(&card.name).strong(),
                    &card.name,
                    "Copy name",
                );
                if let Some(viewers) = card.live_viewers {
                    ui.label(RichText::new("●").color(Color32::from_rgb(0xff, 0x30, 0x30)))
                        .on_hover_text(format!("Live with {} viewers", localize_number(viewers)));
                }
                if let Some(localized) = &card.localized_name {
                    ui.add_space(5.0);
                    copyable(
                        ui,
                        RichText::new(localized).strong(),
                        localized,
                        "Copy localized name",
                    );
                }
                ui.add_space(5.0);
                let (label, copy) = &card.id_label;
                copyable(
                    ui,
                    RichText::new(label).color(Color32::from_gray(0xaa)),
                    copy,
                    "Copy ID",
                );
                // The pin only exists when the card closes by itself.
                if env.auto_close {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.toggle_value(&mut card.pinned, "📌")
                            .on_hover_text("Pin window");
                    });
                }
            });
            if let Some(pronouns) = &card.pronouns {
                ui.label(pronouns);
            }
            ui.label(&card.followers);
            let created = ui.label(&card.created);
            if let Some(tip) = &card.created_tooltip {
                created.on_hover_text(tip);
            }
            if let Some((text, tip)) = &card.followage {
                ui.label(text).on_hover_text(tip);
            }
            if let Some(subage) = &card.subage {
                ui.label(subage);
            }
            if let Some(roles) = &card.roles {
                ui.label(roles);
            }
        });
    });
    ui.separator();

    // Second line: block, ignore highlights, whisper, usercard, logs, 7TV
    // user, (un)mod and (un)vip. It wraps, since Technorino's two buttons
    // make it wider than a narrow card.
    ui.horizontal_wrapped(|ui| {
        if !is_myself {
            let mut blocked = card.blocked;
            let enabled = card.loaded && !card.block_busy && env.my_login.is_some();
            if ui
                .add_enabled(enabled, egui::Checkbox::new(&mut blocked, "Block"))
                .changed()
            {
                if blocked {
                    card.confirm_block = true;
                } else {
                    card.block_busy = true;
                    card.blocked = false;
                    block_changes.push((card.id, false));
                }
            }

            // Exact entries can be unticked; a regex match can't.
            let exact = env
                .blacklist
                .iter()
                .any(|b| !b.regex && b.pattern == card.user_name);
            let by_regex = !exact && env.blacklist.iter().any(|b| b.is_match(&card.user_name));
            let mut ignoring = exact;
            let response = ui.add_enabled(
                card.loaded && !by_regex,
                egui::Checkbox::new(&mut ignoring, "Ignore highlights"),
            );
            let response = if by_regex {
                response.on_disabled_hover_text("Name matched by regex")
            } else {
                response
            };
            if response.changed() {
                actions.push(CardAction::IgnoreHighlights {
                    user: card.user_name.clone(),
                    ignore: ignoring,
                });
            }
        }
        if ui
            .add_enabled(card.loaded, egui::Button::new("Add notes"))
            .clicked()
        {
            let notes = env.user_data.get(&card.user_id).map(|u| u.notes.as_str());
            let name = if card.user_name.is_empty() {
                &card.name
            } else {
                &card.user_name
            };
            card.notes_dialog = Some(NotesDialog::new(name, notes.unwrap_or_default()));
        }
        if ui.button("Whisper").clicked() && !card.user_name.is_empty() {
            actions.push(CardAction::Whisper {
                split: card.split,
                user: card.user_name.clone(),
            });
        }
        // Not for special channels, where the URL would be invalid.
        if !card.channel.starts_with('/') && ui.button("Usercard").clicked() {
            open_url(&format!(
                "https://www.twitch.tv/popout/{}/viewercard/{}",
                card.channel, card.user_name
            ));
        }
        // Technorino's Logs and "7TV User" buttons.
        if !card.channel.starts_with('/')
            && ui
                .add_enabled(!card.user_name.is_empty(), egui::Button::new("Logs"))
                .clicked()
        {
            open_url(&logs_url(env.logs_url, &card.channel, &card.user_name));
        }
        if env.seventv_button
            && let Some(id) = &card.seventv_user_id
            && ui.button("7TV User").clicked()
        {
            open_url(&seventv::user_page(id));
        }
        if is_broadcaster && !is_myself {
            for (label, cmd) in [
                ("Mod", "/mod"),
                ("Unmod", "/unmod"),
                ("VIP", "/vip"),
                ("Unvip", "/unvip"),
            ] {
                if ui.button(label).clicked() {
                    actions.push(command(format!("{cmd} {}", card.user_name)));
                }
            }
        }
    });

    // The notes preview (`updateNotes`), rendered as Markdown.
    let notes = env.user_data.get(&card.user_id).map(|u| u.notes.as_str());
    if let Some(text) = notes_preview(notes, env.hide_notes) {
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut card.notes_cache, text);
    }

    // Third line: TimeoutWidget, for moderators.
    if has_mod_rights && !is_myself {
        ui.separator();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let titled = |ui: &mut egui::Ui, title: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).color(Color32::from_gray(0xbb)));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        add(ui);
                    });
                });
            };
            let button = |text: &str| egui::Button::new(text).min_size(vec2(40.0, 32.0));
            titled(ui, "Unban", &mut |ui| {
                if ui.add(button("✔")).on_hover_text("Unban").clicked() {
                    actions.push(command(format!("/unban {}", card.user_name)));
                }
            });
            titled(ui, "Timeouts", &mut |ui| {
                for b in env.timeout_buttons {
                    let text = format!("{}{}", b.amount, b.unit);
                    if ui.add(button(&text)).clicked() {
                        actions.push(command(format!(
                            "/timeout {} {}",
                            card.user_name,
                            timeout_seconds(b)
                        )));
                    }
                }
            });
            titled(ui, "Ban", &mut |ui| {
                if ui.add(button("🚫")).on_hover_text("Ban").clicked() {
                    actions.push(command(format!("/ban {}", card.user_name)));
                }
            });
        });
    }
    ui.separator();

    // Fourth line: the user's latest messages in the channel.
    let mut messages = Channel::new(&card.channel);
    if let Some(source) = channel {
        card.cold.update(source, &card.user_name);
        messages.messages = card
            .cold
            .found
            .iter()
            .map(|(_, m)| m)
            .chain(
                source
                    .messages
                    .iter()
                    .filter(|m| is_users_message(&card.user_name, m)),
            )
            .filter(|m| !(env.hide_similar && m.similar))
            .cloned()
            .collect();
    }
    if messages.messages.is_empty() {
        ui.vertical_centered(|ui| ui.label("No recent messages"));
    } else {
        let size = ui.available_size().max(MESSAGES_MIN_SIZE);
        ui.allocate_ui(size, |ui| {
            ui.set_min_size(MESSAGES_MIN_SIZE);
            let chat = view.show(
                ui,
                VIEW_ID_BASE - card.id,
                &messages,
                images,
                badges,
                badge_generation,
                None,
            );
            for action in chat {
                actions.push(CardAction::Chat {
                    split: card.split,
                    action,
                });
            }
        });
    }

    // The block confirmation (`QMessageBox::warning`).
    if card.confirm_block {
        let user = card.user_name.clone();
        egui::Window::new(format!("Blocking {user}"))
            .id(egui::Id::unique(("usercard-block", card.id)))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.label(format!(
                    "Blocking {user} can cause unintended side-effects like unfollowing.\n\nAre you sure you want to block {user}?"
                ));
                ui.horizontal(|ui| {
                    if ui.button("Yes").clicked() {
                        card.confirm_block = false;
                        card.block_busy = true;
                        card.blocked = true;
                        block_changes.push((card.id, true));
                    }
                    if ui.button("Cancel").clicked() {
                        card.confirm_block = false;
                    }
                });
            });
    }
}

fn open_url(url: &str) {
    if let Err(err) = webbrowser::open(url) {
        tracing::warn!("could not open {url}: {err}");
    }
}

/// `SplitInput::setWhisperTarget`: replaces a leading `/w name ` (or
/// `.w name `) with one for `user`, or puts one in front.
pub fn set_whisper_target(input: &str, user: &str) -> String {
    let first = input.split(' ').next().unwrap_or_default();
    let rest = if first == "/w" || first == ".w" {
        let after_cmd = input[first.len()..].trim_start_matches(' ');
        match after_cmd.find(' ') {
            Some(i) => &after_cmd[i + 1..],
            None => "",
        }
    } else {
        input
    };
    format!("/w {user} {rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localizes_numbers() {
        assert_eq!(localize_number(0), "0");
        assert_eq!(localize_number(999), "999");
        assert_eq!(localize_number(1000), "1,000");
        assert_eq!(localize_number(1_234_567), "1,234,567");
    }

    #[test]
    fn converts_timeout_buttons() {
        let b = |unit: &str, amount| TimeoutButton {
            unit: unit.into(),
            amount,
        };
        assert_eq!(timeout_seconds(&b("s", 1)), 1);
        assert_eq!(timeout_seconds(&b("m", 10)), 600);
        assert_eq!(timeout_seconds(&b("h", 1)), 3600);
        assert_eq!(timeout_seconds(&b("d", 1)), 86400);
        assert_eq!(timeout_seconds(&b("w", 2)), 1_209_600);
    }

    #[test]
    fn sets_whisper_targets() {
        assert_eq!(set_whisper_target("", "forsen"), "/w forsen ");
        assert_eq!(
            set_whisper_target("hi there", "forsen"),
            "/w forsen hi there"
        );
        assert_eq!(
            set_whisper_target("/w pajlada hi", "forsen"),
            "/w forsen hi"
        );
        assert_eq!(set_whisper_target(".w  pajlada", "forsen"), "/w forsen ");
    }

    #[test]
    fn finds_a_users_messages() {
        let mut chat = Message::system("");
        chat.kind = MessageKind::Chat;
        chat.set_sender_login(Some("forsen"));
        assert!(is_users_message("Forsen", &chat));
        assert!(!is_users_message("pajlada", &chat));
        let timeout = Message::system("forsen has been timed out for 10m.");
        assert!(is_users_message("forsen", &timeout));
        let mut whisper = chat.clone();
        whisper.set_whisper_to(Some("me"));
        assert!(!is_users_message("forsen", &whisper));
    }

    #[test]
    fn logs_urls_fill_the_template() {
        assert_eq!(
            logs_url("", "forsen", "a b"),
            "https://lurkology.com/logs?c=forsen&u=a%20b"
        );
        assert_eq!(
            logs_url("https://x.test/{channel}/{user}", "#c", "u"),
            "https://x.test/%23c/u"
        );
    }
}
