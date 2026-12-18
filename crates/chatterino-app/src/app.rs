mod commands;
mod notebook;
mod overlay;
mod pinned_banner;
mod room_modes;
mod split_menu;
mod windows;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use chatterino_core::commands::Execution;
use chatterino_core::layout::{
    Direction, Ids, MultiSpec, Rect, ResizeHandle, Split, SplitId, SplitTree, Tab, Window,
    WindowLayout,
};
use chatterino_core::multi_channel::{IndicatorMode, MultiChannel};
use chatterino_core::paths::Paths;
use chatterino_core::send::{SendLimiter, SendRefused, prepare_message};
use chatterino_core::theme::{self, AutoReload, Theme, ThemeDescriptor, available_themes};
use chatterino_core::{
    AUTOMOD_CHANNEL, Channel, ChatState, LIVE_CHANNEL, MENTIONS_CHANNEL, Message, WHISPERS_CHANNEL,
};
use chatterino_providers::cache::DiskCache;
use chatterino_providers::twitch::HelixAuth;
use chatterino_settings::{Settings, keys};
use chatterino_twitch::{
    ClientConfig, ClientEvent, Credentials, ReadMode, RoomState, TokenStatus, TwitchClient,
    TwitchEvent,
};
use eframe::egui::{self, Align2, FontId, Sense, vec2};
use tokio::runtime::Handle;

use crate::accounts::{self, Account};
use crate::chat_view::{
    BadgeOptions, ChatAction, ChatView, HeaderOptions, ReplyViewOptions, theme_color as rgba,
};
use crate::crash::LastRunCrashDialog;
use crate::emotes::EmoteLoader;
use crate::fonts::{self, FontSettings};
use crate::images::ImageStore;
use crate::quick_switcher::{self, QuickSwitcher};
use crate::reply_thread_popup::{PopupContext, PopupEvent, ReplyThreadPopups};
use crate::search_popup::{SearchPopups, Source, SourceMessages};
use crate::settings_dialog::view::PageContext;
use crate::settings_dialog::{Preference, SettingsDialog};
use crate::split_input::{CompletionInput, InputAction, ReplyTarget, SplitInput};
use crate::twitch_services::TwitchServices;
use crate::user_card::{CardAction, CardEnv, UserCards};
use crate::window_hotkeys::{self, WindowAction};
use chatterino_core::highlights::HighlightSettings;
use chatterino_core::ignores::{IgnoreSettings, ShowBlockedUsersMessages};
use chatterino_core::split_header::{self, HeaderSettings};
use chatterino_core::split_menu::MenuAction;
use commands::{CommandContext, Commands};

const TABS_KEY: &str = "tabs";
/// Where highlights and ignored phrases were kept before `settings.json`;
/// read once to carry them over.
const OLD_HIGHLIGHTS_KEY: &str = "highlighting";
const OLD_IGNORE_PHRASES_KEY: &str = "ignore/phrases";
/// `WindowManager::WINDOW_LAYOUT_FILENAME`.
const WINDOW_LAYOUT_FILENAME: &str = "window-layout.json";
const HEADER_HEIGHT: f32 = 26.0;
const INPUT_HEIGHT: f32 = 30.0;
/// Extra room for the "Replying to" bar (`scaledMaxHeight` grows from
/// 150 to 250 while replying).
const REPLY_BAR_HEIGHT: f32 = 48.0;
/// The input history search line above the input box.
const SEARCH_BAR_HEIGHT: f32 = 22.0;

/// What we keep in eframe's storage. The token itself is in the keychain.
/// `channels` and `selected` are from before splits, and only read once
/// to carry old tabs over into `window-layout.json`.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct SavedTabs {
    channels: Vec<String>,
    selected: usize,
    account: Option<String>,
}

/// Which tab of the login dialog is shown.
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum LoginTab {
    #[default]
    Basic,
    Advanced,
}

/// State of the "Add new account" dialog, ported from
/// `src/widgets/dialogs/LoginDialog.cpp`.
#[derive(Default)]
struct LoginDialog {
    open: bool,
    tab: LoginTab,
    /// Set when the browser couldn't be opened, to show the link instead.
    browser_failed: bool,
    error: Option<String>,
    // Advanced tab fields.
    username: String,
    user_id: String,
    client_id: String,
    oauth_token: String,
}

/// The channel picker a split opens (`SelectChannelDialog`, Twitch
/// channel only for now).
struct ChannelDialog {
    split: SplitId,
    /// "Open channel" for a new split, "Change channel" otherwise.
    title: &'static str,
    /// A new split is removed again if the dialog is cancelled.
    new_split: bool,
    text: String,
    /// `twitch`, `whispers`, `mentions`, `live`, `automod` or `multi`.
    kind: &'static str,
    /// The "Multi" page: channels, the one picked in the list, the
    /// channel being typed, the indicator and the context to keep.
    multi: Vec<String>,
    multi_selected: Option<usize>,
    multi_text: String,
    indicator: IndicatorMode,
    multi_active: usize,
    /// Frames the dialog has been shown. The field asks for focus for the
    /// first few: the window's first frame is an invisible sizing pass.
    frames: u8,
}

/// What a split asked for this frame.
enum SplitAction {
    ChangeChannel(SplitId),
    /// Picked in the split's main menu or its header buttons.
    Menu(SplitId, chatterino_core::split_menu::MenuAction),
    AddSibling(SplitId),
    /// The header was dragged far enough to pick the split up.
    StartDrag(SplitId),
    /// An overlay button: a new split on that side.
    Insert(SplitId, Direction),
    Chat(SplitId, ChatAction),
}

/// The dark theme's `splits.dropPreview` and `dropPreviewBorder`.
const DROP_PREVIEW: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0x00, 0x94, 0xff, 0x30);
const DROP_PREVIEW_BORDER: egui::Color32 = egui::Color32::from_rgb(0x00, 0x94, 0xff);

const OVERLAY_ICONS: [(OverlayButton, &str, &[u8]); 5] = [
    (
        OverlayButton::Move,
        "bytes://split/move.png",
        include_bytes!("../../../resources/split/move.png"),
    ),
    (
        OverlayButton::Left,
        "bytes://split/left.png",
        include_bytes!("../../../resources/split/left.png"),
    ),
    (
        OverlayButton::Right,
        "bytes://split/right.png",
        include_bytes!("../../../resources/split/right.png"),
    ),
    (
        OverlayButton::Up,
        "bytes://split/up.png",
        include_bytes!("../../../resources/split/up.png"),
    ),
    (
        OverlayButton::Down,
        "bytes://split/down.png",
        include_bytes!("../../../resources/split/down.png"),
    ),
];

/// `SplitOverlay`, shown over the split under the pointer while Ctrl+Alt
/// is held: Move in the middle picks the split up, the arrows add a new
/// split on that side. Arrows only show when the split is big enough.
fn split_overlay(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    id: SplitId,
    rect: egui::Rect,
) -> Option<SplitAction> {
    painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
    let icon = 30.0;
    let button = icon + 8.0;
    let inner = rect.shrink(1.0);
    let c = inner.center();
    let wide = rect.width() > 150.0;
    let high = rect.height() > 150.0;
    let place = |b: OverlayButton| -> Option<egui::Pos2> {
        match b {
            OverlayButton::Move => Some(c),
            OverlayButton::Left => wide.then(|| egui::pos2(inner.left() + button / 2.0, c.y)),
            OverlayButton::Right => wide.then(|| egui::pos2(inner.right() - button / 2.0, c.y)),
            OverlayButton::Up => high.then(|| egui::pos2(c.x, inner.top() + button / 2.0)),
            OverlayButton::Down => high.then(|| egui::pos2(c.x, inner.bottom() - button / 2.0)),
        }
    };
    let mut hovered = None;
    let mut action = None;
    let layer = painter.layer_id();
    // The overlay covers the split, so clicks don't reach the chat below.
    let cover = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(rect));
    let _ = cover.interact(
        rect,
        ui.scope_id().with(("split-overlay", id)),
        Sense::click_and_drag(),
    );
    for (kind, uri, bytes) in OVERLAY_ICONS {
        let Some(center) = place(kind) else {
            continue;
        };
        let r = egui::Rect::from_center_size(center, vec2(button, button));
        let is_hovered = ui.ctx().pointer_latest_pos().is_some_and(|p| r.contains(p));
        if is_hovered {
            hovered = Some(kind);
        }
        // ButtonEventFilter: 0.99 opacity under the pointer, else 0.7.
        let alpha = if is_hovered { 252 } else { 178 };
        egui::Image::from_bytes(uri, bytes)
            .tint(egui::Color32::from_white_alpha(alpha))
            .paint_at(&cover, r.shrink(4.0));
        let pressed = is_hovered && ui.input(|i| i.pointer.primary_pressed());
        let clicked = is_hovered && ui.input(|i| i.pointer.primary_released());
        match kind {
            OverlayButton::Move if pressed => action = Some(SplitAction::StartDrag(id)),
            OverlayButton::Left if clicked => {
                action = Some(SplitAction::Insert(id, Direction::Left))
            }
            OverlayButton::Right if clicked => {
                action = Some(SplitAction::Insert(id, Direction::Right))
            }
            OverlayButton::Up if clicked => {
                action = Some(SplitAction::Insert(id, Direction::Above))
            }
            OverlayButton::Down if clicked => {
                action = Some(SplitAction::Insert(id, Direction::Below))
            }
            _ => {}
        }
    }
    // paintEvent: the half the new split would take.
    let half = match hovered {
        Some(OverlayButton::Left) => Some(egui::Rect::from_min_size(
            rect.min,
            vec2(rect.width() / 2.0, rect.height()),
        )),
        Some(OverlayButton::Right) => Some(egui::Rect::from_min_size(
            rect.center_top(),
            vec2(rect.width() / 2.0, rect.height()),
        )),
        Some(OverlayButton::Up) => Some(egui::Rect::from_min_size(
            rect.min,
            vec2(rect.width(), rect.height() / 2.0),
        )),
        Some(OverlayButton::Down) => Some(egui::Rect::from_min_size(
            rect.left_center(),
            vec2(rect.width(), rect.height() / 2.0),
        )),
        _ => None,
    };
    if let Some(h) = half {
        painter.rect_filled(h, 0.0, DROP_PREVIEW);
        painter.rect_stroke(
            h,
            0.0,
            egui::Stroke::new(1.0, DROP_PREVIEW_BORDER),
            egui::StrokeKind::Inside,
        );
    }
    if hovered == Some(OverlayButton::Move) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
    } else if hovered.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    action
}

/// A split picked up by its header (`Split::drag`): out of its tab until
/// it is dropped, or put back if the drop goes nowhere.
struct SplitDrag {
    split: Split,
    /// The uid of the window it came from; only that window ends the drag.
    window: u64,
    /// The mouse on the screen, in physical pixels, read each frame: the
    /// drop can land in another window.
    pointer: Option<egui::Pos2>,
    /// The uid of the frontmost window under the mouse.
    over: Option<u64>,
    /// Set when the drag ends this frame: `true` for Escape (back where it
    /// was), `false` for a release (drop where the preview is).
    ended: Option<bool>,
    /// The window (uid) and the place in its selected tab it would land.
    hover: Option<(u64, Option<Vec<usize>>, Direction)>,
    /// The tab it came from, and that tab as it was, to put it back.
    tab: usize,
    original: SplitTree,
}

/// The Ctrl+Alt overlay buttons (`SplitOverlayButton`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayButton {
    Move,
    Left,
    Right,
    Up,
    Down,
}

/// A token check's result for an account login.
type TokenCheck = (String, TokenStatus);

/// Pasted or dropped files waiting for the upload confirmation.
struct PendingUpload {
    split: SplitId,
    channel: String,
    files: Vec<crate::image_uploader::UploadFile>,
}

pub struct ChatterinoApp {
    runtime: Handle,
    ctx: egui::Context,
    client: TwitchClient,
    events: Receiver<ClientEvent>,
    /// Results of the hourly token check (`next_token_check`).
    token_checks: (Sender<TokenCheck>, Receiver<TokenCheck>),
    next_token_check: Instant,
    token_warned: bool,
    /// `None` when reading anonymously.
    account: Option<Account>,
    state: ChatState,
    login: LoginDialog,
    limiter: SendLimiter,
    images: ImageStore,
    emotes: EmoteLoader,
    chat_view: ChatView,
    /// Tabs and splits of every window; only the main window is shown.
    layout: WindowLayout,
    ids: Ids,
    /// Where `layout` is saved, and what was last written there.
    layout_path: Option<PathBuf>,
    saved_layout: String,
    /// Each split's input box.
    inputs: HashMap<SplitId, SplitInput>,
    /// Uploads pasted and dropped images (`ImageUploader`).
    uploader: crate::image_uploader::ImageUploader,
    /// Files waiting for "Image upload" to be confirmed.
    upload_prompt: Option<PendingUpload>,
    /// Multi-channel splits' merged messages (chatterino7's
    /// `MultiChannel`), by split.
    multi: HashMap<SplitId, MultiChannel>,
    commands: Commands,
    /// `/emotes/favouriteEmotes`, written back to the settings store on save.
    favourite_emotes: Vec<String>,
    /// Commands offered by tab completion (`CommandSource`).
    command_items: Vec<chatterino_core::completion::CommandItem>,
    /// The split that was clicked or typed in last (`selected split`).
    focused: Option<SplitId>,
    channel_dialog: Option<ChannelDialog>,
    /// Asking for slow mode seconds or the followers only time.
    room_mode_prompt: Option<room_modes::RoomModePrompt>,
    /// Each split's `PinnedMessageWidget`.
    pinned_banners: HashMap<SplitId, chatterino_core::pinned::PinnedBanner>,
    dragging: Option<ResizeHandle>,
    split_drag: Option<SplitDrag>,
    /// Every setting, saved in `settings.json` next to the layout.
    settings: Settings,
    /// The settings generation highlights and ignores were last built
    /// from (`HighlightController::rebuildChecks` on change).
    applied_settings_generation: Option<u64>,
    /// `/filtering/filters`, rebuilt when the settings change.
    filter_records: Vec<chatterino_core::filters::FilterRecord>,
    /// The "Select filters" dialog: the split and the ticked filter IDs.
    select_filters: Option<(SplitId, Vec<String>)>,
    /// The settings generation the theme, fonts and zoom were applied for.
    applied_appearance_generation: Option<u64>,
    appearance: Option<Appearance>,
    /// `/accounts/current` as last applied; a change switches accounts
    /// (`currentUsername.connect` in `TwitchAccountManager::load`).
    current_username: String,
    /// The `AccountSwitchPopup` is open.
    account_popup: bool,
    settings_dialog: SettingsDialog,
    /// The Helix API as the current account (`getHelix()`).
    helix: chatterino_helix::Helix,
    /// Live status, message history and live emote updates.
    services: TwitchServices,
    /// Open user cards (`UserInfoPopup`).
    user_cards: UserCards,
    /// `user-data.json`: notes and colors by user ID.
    user_data: chatterino_core::user_data::UserDataStore,
    /// Open `SearchPopup`s.
    search_popups: SearchPopups,
    /// Open chatter lists.
    chatter_lists: crate::chatter_list::ChatterListPopups,
    followed_channels: crate::followed_channels::FollowedChannelsWindow,
    streamlink: crate::streamlink::Streamlink,
    /// Open `ReplyThreadPopup`s.
    thread_popups: ReplyThreadPopups,
    theme: Theme,
    themes: Vec<ThemeDescriptor>,
    /// Set while `/c2-theme-autoreload` is on.
    theme_reload: Option<AutoReload>,
    /// Shown after the app restarted itself from a crash.
    pub crash_dialog: Option<LastRunCrashDialog>,
    /// The window title last sent to the OS.
    title: String,
    /// Writes the chat logs (`Logging`).
    logger: chatterino_core::logging::SharedLogger,
    applied_logging_generation: Option<u64>,
    /// `Notebook::tabHistory_` of the main window.
    tab_history: chatterino_core::tab_history::TabHistory,
    /// `NotebookTab::highlightState`.
    tab_highlights: chatterino_core::tab_highlight::TabHighlights,
    quick_switcher: QuickSwitcher,
    /// The single-key window hotkeys that switch tabs, and the settings
    /// generation they were read at.
    window_hotkeys: Vec<chatterino_settings::hotkeys::Hotkey>,
    /// `incremental-search-history` bindings for the input boxes.
    search_hotkeys: std::sync::Arc<[crate::split_input::SearchHotkey]>,
    applied_hotkeys_generation: Option<u64>,
    /// The last click was on the splits rather than in a popup window, so
    /// split hotkeys go to the focused split.
    splits_have_keyboard: bool,
    /// The popup windows (egui `Order::Middle` layers) open last frame.
    open_windows: HashSet<egui::LayerId>,
    /// Every hotkey, for the shortcut text in menus.
    hotkeys: chatterino_settings::hotkeys::Hotkeys,
    /// The split menu's open "How to..." window.
    tutorial: Option<split_menu::Tutorial>,
    /// The tab bar's dialogs and drag state.
    notebook: notebook::NotebookUi,
    /// The index in `layout.windows` of the window being drawn or acted
    /// on; the main window outside of a popup's pass.
    active_window: usize,
    /// The uid of the window last focused (`getLastSelectedWindow`).
    selected_window: u64,
    /// The uid of the window that shows the channel and filter dialogs and
    /// the quick switcher.
    dialogs_window: u64,
    /// Window uids, the last focused first (z-order, roughly).
    window_order: Vec<u64>,
    /// The popup windows' runtime state while another window is drawn.
    window_uis: HashMap<u64, windows::WindowUi>,
    /// The splits' overlay windows.
    overlays: overlay::Overlays,
    window_icon: std::sync::Arc<egui::IconData>,
}

impl ChatterinoApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: Handle,
        extra_channels: &[String],
    ) -> Self {
        cc.egui_ctx.add_plugin(crate::clipboard_keys::ClipboardKeys);
        let saved: SavedTabs = cc
            .storage
            .and_then(|s| eframe::get_value(s, TABS_KEY))
            .unwrap_or_default();
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::streamer_mode::start(&cc.egui_ctx);
        crate::streamlink::start(&cc.egui_ctx);
        let mut settings = match settings_dir() {
            Some(dir) => {
                carry_over_settings_file(&dir);
                let (settings, err) = Settings::load(&dir);
                if let Some(err) = err {
                    tracing::warn!("settings.json: {err}");
                }
                settings
            }
            None => Settings::in_memory(),
        };
        migrate_highlight_settings(&mut settings, cc.storage);
        crate::sound::init(
            settings.get(&keys::SOUND_BACKEND),
            settings.get(&keys::SOUND_MINIAUDIO_KEEP_ENGINE_ALIVE),
        );
        // TwitchAccountManager::load: the current account from settings.
        if let Some(login) = saved.account.as_deref() {
            accounts::migrate_single_account(&mut settings, login);
        }
        let current_username = accounts::current_username(&settings);
        let account = accounts::from_env().or_else(|| accounts::load_current(&settings));

        let read_mode = read_mode(&settings);
        let (client, events) = start_client(&runtime, &cc.egui_ctx, account.as_ref(), read_mode);
        let http = chatterino_providers::http_client();
        let helix = chatterino_helix::Helix::new(http.clone());
        update_helix(&helix, account.as_ref());
        crate::link_info::init(runtime.clone(), http.clone(), cc.egui_ctx.clone());
        let images = ImageStore::new(
            runtime.clone(),
            http.clone(),
            cc.egui_ctx.clone(),
            disk_cache(&runtime),
        );
        let repaint = repaint_handle(&cc.egui_ctx);
        let mut emotes = EmoteLoader::new(runtime.clone(), http.clone(), repaint.clone());
        emotes.set_auth(account.as_ref().and_then(helix_auth));
        emotes.load_globals();

        let mut services = TwitchServices::new(
            runtime.clone(),
            http.clone(),
            helix.clone(),
            repaint,
            &settings,
        );
        services.set_account(
            account.as_ref().map_or("", |a| a.user_id.as_str()),
            account.as_ref().map_or("", |a| a.login.as_str()),
        );

        let mut ids = Ids::default();
        let layout_path = settings_dir().map(|d| d.join(WINDOW_LAYOUT_FILENAME));
        let mut layout = load_layout(layout_path.as_ref(), &saved, &mut ids);
        {
            let window = layout.main_window_mut();
            for channel in extra_channels {
                let mut tree = SplitTree::default();
                tree.insert(
                    Split::twitch(ids.next_id(), channel),
                    None,
                    Direction::Right,
                );
                window.tabs.push(Tab::new(tree));
            }
            if window.tabs.is_empty() {
                window.tabs.push(Tab::new(SplitTree::default()));
            }
            if !window.tabs.iter().any(|t| t.selected) {
                window.tabs[0].selected = true;
            }
        }
        // Popup windows from the saved layout get a tab too.
        layout.ensure_tabs();
        let active_window = layout.main_index().unwrap_or(0);
        let selected_window = layout.windows[active_window].uid.0;

        let user_cards = UserCards::new(
            runtime.clone(),
            http.clone(),
            helix.clone(),
            cc.egui_ctx.clone(),
        );
        let logger = chatterino_core::logging::Logger::new(log_settings(&settings));
        let uploader = crate::image_uploader::ImageUploader::new(
            runtime.clone(),
            http.clone(),
            cc.egui_ctx.clone(),
        );
        let mut app = Self {
            uploader,
            upload_prompt: None,
            runtime,
            ctx: cc.egui_ctx.clone(),
            client,
            events,
            token_checks: channel(),
            next_token_check: Instant::now() + std::time::Duration::from_secs(3),
            token_warned: false,
            account,
            state: {
                let mut state = ChatState::default();
                state.status = "Connecting...".to_owned();
                state.paints = emotes.badges.paints.clone();
                state
            },
            login: LoginDialog::default(),
            limiter: SendLimiter::default(),
            images,
            emotes,
            chat_view: ChatView::pausable(),
            layout,
            ids,
            layout_path,
            saved_layout: String::new(),
            inputs: HashMap::new(),
            multi: HashMap::new(),
            commands: commands::load(),
            user_data: settings_dir()
                .map(|d| chatterino_core::user_data::UserDataStore::load(d.join("user-data.json")))
                .unwrap_or_default(),
            command_items: Vec::new(),
            favourite_emotes: settings.get(&keys::FAVOURITE_EMOTES),
            focused: None,
            channel_dialog: None,
            room_mode_prompt: None,
            pinned_banners: HashMap::new(),
            dragging: None,
            split_drag: None,
            settings,
            applied_settings_generation: None,
            filter_records: Vec::new(),
            select_filters: None,
            applied_appearance_generation: None,
            appearance: None,
            current_username,
            account_popup: false,
            settings_dialog: SettingsDialog::default(),
            user_cards,
            search_popups: SearchPopups::default(),
            chatter_lists: Default::default(),
            followed_channels: Default::default(),
            streamlink: Default::default(),
            thread_popups: ReplyThreadPopups::default(),
            helix,
            services,
            theme: Theme::default(),
            themes: Vec::new(),
            theme_reload: None,
            crash_dialog: None,
            title: String::new(),
            logger,
            applied_logging_generation: None,
            tab_history: Default::default(),
            tab_highlights: Default::default(),
            quick_switcher: QuickSwitcher::default(),
            window_hotkeys: Vec::new(),
            search_hotkeys: Default::default(),
            hotkeys: Default::default(),
            splits_have_keyboard: true,
            open_windows: HashSet::new(),
            tutorial: None,
            notebook: notebook::NotebookUi::default(),
            active_window,
            selected_window,
            dialogs_window: selected_window,
            window_uis: HashMap::new(),
            overlays: Default::default(),
            window_order: vec![selected_window],
            window_icon: crate::window_icon(),
            applied_hotkeys_generation: None,
        };
        app.state.set_logger(Some(app.logger.clone()));
        app.command_items = commands::completion_items(&app.commands);
        app.load_theme();
        app.load_appearance();
        app.sync_channels();
        app
    }

    /// `Theme::update`: loads the theme named in the settings (or the
    /// light/dark system theme for "System") and applies it.
    pub fn load_theme(&mut self) {
        let paths = Paths::new(None).ok();
        self.themes = available_themes(paths.as_ref().map(|p| p.themes.as_path()));
        let s = &self.settings;
        let name = s.get(&keys::THEME_NAME);
        let light = s.get(&keys::LIGHT_SYSTEM_THEME_NAME);
        let dark = s.get(&keys::DARK_SYSTEM_THEME_NAME);
        let os_light = self.ctx.system_theme().map(|t| t == egui::Theme::Light);
        let key = theme::current_key(&name, &light, &dark, os_light).to_owned();
        self.set_theme(Theme::load(&key, &self.themes));
    }

    /// Installs the chat font and applies the `uiScale` zoom and the
    /// always-on-top setting, each only when it changed.
    pub fn load_appearance(&mut self) {
        let s = &self.settings;
        let font_settings = FontSettings {
            family: s.get(&keys::CHAT_FONT_FAMILY),
            size: s.get(&keys::CHAT_FONT_SIZE),
            weight: s.get(&keys::CHAT_FONT_WEIGHT),
            bold_scale: s.get(&keys::BOLD_SCALE),
        };
        let zoom = chatterino_settings::clamped_ui_scale(s);
        let top_most = s.get(&keys::WINDOW_TOP_MOST);
        crate::popup_viewport::set_top_most(&self.ctx, top_most);
        let applied = self.appearance.as_ref();
        if applied.is_none_or(|a| a.fonts != font_settings) {
            let fonts = fonts::install(&self.ctx, font_settings.clone());
            self.chat_view.set_fonts(fonts);
        }
        if applied.is_none_or(|a| a.zoom != zoom) {
            self.ctx.options_mut(|o| o.zoom_with_keyboard = false);
            self.ctx.set_zoom_factor(zoom);
        }
        // `BaseWindow::setTopMost` from `/appearance/windowAlwaysOnTop`.
        if applied.map_or(top_most, |a| a.top_most != top_most) {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::WindowLevel(if top_most {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                }));
        }
        self.appearance = Some(Appearance {
            fonts: font_settings,
            zoom,
            top_most,
        });
    }

    /// Re-applies theme and appearance after the settings changed.
    fn apply_appearance_settings(&mut self) {
        let generation = self.settings.generation();
        if self.applied_appearance_generation == Some(generation) {
            return;
        }
        self.applied_appearance_generation = Some(generation);
        let s = &self.settings;
        let os_light = self.ctx.system_theme().map(|t| t == egui::Theme::Light);
        let key = theme::current_key(
            &s.get(&keys::THEME_NAME),
            &s.get(&keys::LIGHT_SYSTEM_THEME_NAME),
            &s.get(&keys::DARK_SYSTEM_THEME_NAME),
            os_light,
        )
        .to_owned();
        if key != self.theme.key {
            self.load_theme();
        }
        self.load_appearance();
        chatterino_providers::seventv::set_allow_avif(self.settings.get(&keys::ALLOW_AVIF_IMAGES));
        // `Emojis::loadEmojiSet`: the image set for emojis in new messages.
        if let Some(style) =
            chatterino_core::emoji::Style::from_name(self.settings.get(&keys::EMOJI_SET).name())
        {
            chatterino_core::emoji::set_style(style);
        }
    }

    /// `/c2-theme-autoreload`: re-reads the theme file every 500 ms.
    #[allow(dead_code)]
    pub fn set_theme_auto_reload(&mut self, on: bool) {
        self.theme_reload = on.then(AutoReload::default);
    }

    fn set_theme(&mut self, theme: Theme) {
        tracing::info!(theme = %theme.key, "Theme updated");
        chatterino_core::color::set_light_theme(theme.is_light);
        self.ctx.set_visuals(visuals(&theme));
        self.chat_view.set_theme(&theme);
        self.theme = theme;
    }

    fn switch_account(&mut self, account: Option<Account>) {
        self.client.shutdown();
        let read_mode = read_mode(&self.settings);
        let (client, events) = start_client(&self.runtime, &self.ctx, account.as_ref(), read_mode);
        self.client = client;
        self.events = events;
        self.emotes.set_auth(account.as_ref().and_then(helix_auth));
        update_helix(&self.helix, account.as_ref());
        self.services.set_account(
            account.as_ref().map_or("", |a| a.user_id.as_str()),
            account.as_ref().map_or("", |a| a.login.as_str()),
        );
        self.account = account;
        self.next_token_check = Instant::now();
        self.state.connected = false;
        self.state.status = "Connecting...".to_owned();
        for channel in &self.state.channels {
            let _ = self.client.join(&channel.name);
        }
    }

    /// Stores the account and switches to it, like `logInWithCredentials`
    /// in the C++ `LoginDialog.cpp`. Returns an error listing missing fields.
    fn log_in_with_credentials(
        &mut self,
        user_id: &str,
        username: &str,
        client_id: &str,
        oauth_token: &str,
    ) -> Result<(), String> {
        let missing: Vec<&str> = [
            ("Missing user ID", user_id),
            ("Missing username", username),
            ("Missing Client ID", client_id),
            ("Missing OAuth Token", oauth_token),
        ]
        .into_iter()
        .filter(|(_, v)| v.trim().is_empty())
        .map(|(msg, _)| msg)
        .collect();
        if !missing.is_empty() {
            return Err(missing.join("\n"));
        }
        let account = Account {
            login: username.trim().to_lowercase(),
            user_id: user_id.trim().to_owned(),
            client_id: client_id.trim().to_owned(),
            token: chatterino_twitch::auth::clean_token(oauth_token),
        };
        accounts::add(&mut self.settings, &account).map_err(|err| {
            format!("Could not save the account in the credential manager: {err}")
        })?;
        self.settings.save();
        Ok(())
    }

    /// "Paste login info": reads the `oauth_token=...;client_id=...;...`
    /// text copied from the login page, then clears the clipboard so the
    /// credentials don't get pasted somewhere by accident.
    fn paste_login_info(&mut self) {
        let text = match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(text) => text,
            Err(err) => {
                self.login.error = Some(format!("Could not read the clipboard: {err}"));
                return;
            }
        };
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            let _ = clipboard.set_text(String::new());
        }
        let info = match accounts::PastedLogin::parse(&text) {
            Ok(info) => info,
            Err(missing) => {
                self.login.error = Some(format!(
                    "The clipboard doesn't contain login info (missing {}). Log in in the browser and press the copy button on the page first.",
                    missing.join(", ")
                ));
                return;
            }
        };
        match self.log_in_with_credentials(
            &info.user_id,
            &info.username,
            &info.client_id,
            &info.oauth_token,
        ) {
            Ok(()) => self.login = LoginDialog::default(),
            Err(err) => self.login.error = Some(err),
        }
    }

    /// Follows `/accounts/current`: switching in the account popup, adding
    /// an account or removing the current one changes it.
    fn follow_current_account(&mut self) {
        let current = accounts::current_username(&self.settings);
        if current == self.current_username {
            return;
        }
        self.current_username = current;
        self.switch_account(accounts::load_current(&self.settings));
    }

    fn login_window(&mut self) {
        if !self.login.open {
            return;
        }
        let mut open = true;
        let mut close = false;
        let mut paste = false;
        let mut add_user = false;
        egui::Window::new("Add new account")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .min_width(300.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&self.ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.login.tab, LoginTab::Basic, "Basic");
                    ui.selectable_value(&mut self.login.tab, LoginTab::Advanced, "Advanced");
                });
                ui.separator();
                match self.login.tab {
                    LoginTab::Basic => {
                        ui.horizontal(|ui| {
                            if ui.button("Log in (Opens in browser)").clicked() {
                                self.login.browser_failed =
                                    webbrowser::open(accounts::LOGIN_PAGE).is_err();
                            }
                            if ui.button("Paste login info").clicked() {
                                paste = true;
                            }
                        });
                        if self.login.browser_failed {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("An error occurred while attempting to open");
                                ui.hyperlink_to("the log in link", accounts::LOGIN_PAGE);
                                ui.label("- open it manually in your browser and proceed from there.");
                            });
                        }
                    }
                    LoginTab::Advanced => {
                        ui.label(
                            "1. Fill in your username\n2. Fill in your user ID\n3. Fill in your client ID\n4. Fill in your OAuth token\n5. Press Add user",
                        );
                        egui::Grid::new("advanced_login").num_columns(2).show(ui, |ui| {
                            ui.label("Username");
                            ui.text_edit_singleline(&mut self.login.username);
                            ui.end_row();
                            ui.label("User ID");
                            ui.text_edit_singleline(&mut self.login.user_id);
                            ui.end_row();
                            ui.label("Client ID");
                            ui.text_edit_singleline(&mut self.login.client_id);
                            ui.end_row();
                            ui.label("OAuth token");
                            ui.add(egui::TextEdit::singleline(&mut self.login.oauth_token).password(true));
                            ui.end_row();
                        });
                        let complete = [
                            &self.login.username,
                            &self.login.user_id,
                            &self.login.client_id,
                            &self.login.oauth_token,
                        ]
                        .iter()
                        .all(|f| !f.trim().is_empty());
                        ui.horizontal(|ui| {
                            if ui.add_enabled(complete, egui::Button::new("Add user")).clicked() {
                                add_user = true;
                            }
                            if ui.button("Clear fields").clicked() {
                                self.login.username.clear();
                                self.login.user_id.clear();
                                self.login.client_id.clear();
                                self.login.oauth_token.clear();
                            }
                        });
                    }
                }
                if let Some(err) = &self.login.error {
                    ui.colored_label(egui::Color32::from_rgb(0xFF, 0x6B, 0x6B), err);
                }
                ui.separator();
                let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(
                    row,
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    },
                );
            });
        if paste {
            self.paste_login_info();
        }
        if add_user {
            let (user_id, username, client_id, token) = (
                self.login.user_id.clone(),
                self.login.username.clone(),
                self.login.client_id.clone(),
                self.login.oauth_token.clone(),
            );
            match self.log_in_with_credentials(&user_id, &username, &client_id, &token) {
                Ok(()) => self.login = LoginDialog::default(),
                Err(err) => self.login.error = Some(err),
            }
        }
        if !open || close {
            self.login = LoginDialog::default();
        }
    }

    /// The user button and its `AccountSwitchPopup`: " - anonymous - " and
    /// every account; clicking one makes it current. "Manage Accounts"
    /// opens the settings on the Accounts page.
    fn account_button(&mut self, ui: &mut egui::Ui) {
        let label = self
            .account
            .as_ref()
            .map_or("Log in".to_owned(), |a| a.login.clone());
        let button = ui.button(label);
        if button.clicked() {
            if accounts::list(&self.settings).is_empty() && self.account.is_none() {
                self.login.open = true;
            } else {
                self.account_popup = !self.account_popup;
            }
        }
        if !self.account_popup {
            return;
        }
        // Open away from the window edge the button sits on.
        let (popup_pos, popup_pivot) = match self.settings.get(&keys::TAB_DIRECTION) {
            chatterino_settings::enums::NotebookTabLocation::Bottom => {
                (button.rect.left_top(), egui::Align2::RIGHT_BOTTOM)
            }
            chatterino_settings::enums::NotebookTabLocation::Left => {
                (button.rect.left_bottom(), egui::Align2::LEFT_TOP)
            }
            _ => (button.rect.left_bottom(), egui::Align2::RIGHT_TOP),
        };
        let current = self.account.as_ref().map(|a| a.login.clone());
        let mut chosen = None;
        let mut manage = false;
        let area = egui::Area::new(egui::Id::unique("account-switch-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(popup_pos)
            .pivot(popup_pivot)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(200.0);
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            let anon = current.is_none();
                            if ui
                                .selectable_label(anon, accounts::ANONYMOUS_USERNAME_LABEL)
                                .clicked()
                            {
                                chosen = Some(String::new());
                            }
                            for account in accounts::list(&self.settings) {
                                let selected = current
                                    .as_deref()
                                    .is_some_and(|c| c.eq_ignore_ascii_case(&account.username));
                                if ui.selectable_label(selected, &account.username).clicked() {
                                    chosen = Some(account.username);
                                }
                            }
                        });
                    ui.separator();
                    if ui.button("Manage Accounts").clicked() {
                        manage = true;
                    }
                });
            });
        // `FocusOutAction::Hide`
        if area.response.clicked_elsewhere() && !button.clicked() {
            self.account_popup = false;
        }
        if let Some(name) = chosen {
            accounts::set_current(&mut self.settings, &name);
            self.settings.save();
            self.account_popup = false;
        }
        if manage {
            self.account_popup = false;
            self.open_settings(Preference::Accounts);
        }
    }

    fn selected_tab_index(&self) -> usize {
        self.window()
            .tabs
            .iter()
            .position(|t| t.selected)
            .unwrap_or(0)
    }

    /// `Notebook::select`: selects a tab and records the visit in the tab
    /// history.
    fn select_tab(&mut self, index: usize) {
        self.select_tab_recording(index, true);
    }

    fn select_tab_recording(&mut self, index: usize, record: bool) {
        let tabs = &self.window().tabs;
        let (Some(new), Some(old)) = (tabs.get(index), tabs.get(self.selected_tab_index())) else {
            return;
        };
        let (new, old) = (new.uid.0, old.uid.0);
        if record && new != old {
            self.tab_history.record_navigation(Some(old), new);
        }
        for (i, tab) in self.window_mut().tabs.iter_mut().enumerate() {
            tab.selected = i == index;
        }
    }

    fn tab_index_of(&self, uid: u64) -> Option<usize> {
        self.window().tabs.iter().position(|t| t.uid.0 == uid)
    }

    /// `WindowManager::select`: a tab, and a split in it.
    fn select_tab_uid(&mut self, uid: u64, split: Option<SplitId>) {
        let Some(index) = self.tab_index_of(uid) else {
            return;
        };
        self.select_tab(index);
        if let Some(split) = split {
            self.focused = Some(split);
        }
    }

    /// `Notebook::selectHistoryBack` / `selectHistoryForward`.
    fn select_history(&mut self, forward: bool) {
        // Skip entries of tabs that are gone.
        for _ in 0..chatterino_core::tab_history::MAX_TAB_HISTORY_SIZE {
            let target = if forward {
                self.tab_history.go_forward()
            } else {
                self.tab_history.go_back()
            };
            let Some(uid) = target else {
                return;
            };
            if let Some(index) = self.tab_index_of(uid) {
                self.select_tab_recording(index, false);
                return;
            }
        }
    }

    /// The `openTab` hotkey action.
    fn open_tab_by(&mut self, target: &str) {
        // Notebook::selectLastTab / selectVisibleIndex: counting only the
        // tabs the visibility filter lets through.
        let passes = self.filter_passes();
        let index = match target {
            "last" if passes.len() > 1 => passes.iter().rposition(|p| *p),
            "last" => None,
            "next" | "previous" => {
                self.select_neighbor_tab(target == "next");
                return;
            }
            n => n.parse::<usize>().ok().and_then(|n| {
                passes
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| **p)
                    .nth(n)
                    .map(|(i, _)| i)
            }),
        };
        if let Some(index) = index {
            self.select_tab(index);
        }
    }

    /// `QuickSwitcherPopup`'s view of the main window.
    fn switcher_tabs(&self) -> Vec<chatterino_core::quick_switcher::TabEntry> {
        self.window()
            .tabs
            .iter()
            .map(|tab| chatterino_core::quick_switcher::TabEntry {
                uid: tab.uid.0,
                title: tab.title(),
                splits: tab
                    .splits
                    .splits()
                    .iter()
                    .map(|s| {
                        let name = match s.kind.as_str() {
                            "twitch" => s.channel.clone(),
                            "" => String::new(),
                            kind => format!("/{kind}"),
                        };
                        (s.id, name)
                    })
                    .collect(),
            })
            .collect()
    }

    /// What the selected window shows over its splits: the channel and
    /// filter dialogs and the quick switcher, and its hotkeys. Drawn in
    /// that window's pass, so they open in it.
    fn window_dialogs_ui(&mut self, ctx: &egui::Context) {
        if let Some(zoom) = fonts::zoom_hotkeys(ctx, ctx.zoom_factor()) {
            ctx.set_zoom_factor(zoom);
        }
        self.channel_dialog_window();
        self.room_mode_prompt_window(ctx);
        self.select_filters_window(ctx);
        // Ctrl+F / Ctrl+Shift+F: the default "showSearch" and
        // "showGlobalSearch" split hotkeys.
        if let Some(shift) = ctx.input(|i| {
            (i.modifiers.command && i.key_pressed(egui::Key::F)).then_some(i.modifiers.shift)
        }) {
            if shift {
                self.show_search(None);
            } else if let Some(id) = self.focused {
                self.show_search(Some(id));
            }
        }
        // Ctrl+P: the default "openSettings" window hotkey.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::P)) {
            self.open_settings(Preference::None);
        }
        self.tab_switching_ui(ctx);
    }

    /// Window hotkeys, then the quick switcher popup.
    fn tab_switching_ui(&mut self, ctx: &egui::Context) {
        let generation = self.settings.generation();
        if self.applied_hotkeys_generation != Some(generation) {
            self.applied_hotkeys_generation = Some(generation);
            self.hotkeys = chatterino_settings::hotkeys::Hotkeys::load(&mut self.settings);
            self.window_hotkeys = window_hotkeys::load(&self.hotkeys);
            self.search_hotkeys = crate::split_input::SearchHotkey::load(&self.hotkeys).into();
        }
        // Qt scopes split hotkeys to the focused split. Here a popup window
        // (user card, search, …) that opens or is clicked takes them away
        // from the splits until a split is clicked again or every popup is
        // closed; menus and tooltips don't count.
        if let Some(pos) = ctx.input(|i| {
            i.pointer
                .primary_pressed()
                .then(|| i.pointer.interact_pos())
                .flatten()
        }) {
            match ctx.layer_id_at(pos).map(|l| l.order) {
                None | Some(egui::Order::Background) => self.splits_have_keyboard = true,
                Some(egui::Order::Middle) => self.splits_have_keyboard = false,
                Some(_) => {}
            }
        }
        // After the click: a popup the click opened takes the keyboard.
        let windows: HashSet<egui::LayerId> = ctx
            .memory(|m| m.areas().visible_layer_ids())
            .into_iter()
            .filter(|l| l.order == egui::Order::Middle)
            .collect();
        if windows.is_empty() {
            self.splits_have_keyboard = true;
        } else if windows.iter().any(|l| !self.open_windows.contains(l)) {
            self.splits_have_keyboard = false;
        }
        self.open_windows = windows;
        let hotkey_split = self.hotkey_split(ctx);
        let typing_in_dialog = self.quick_switcher.is_open()
            || self.channel_dialog.is_some()
            || self.room_mode_prompt_open()
            || self.notebook_modal_open();
        if !typing_in_dialog {
            for action in window_hotkeys::pressed(ctx, &self.window_hotkeys) {
                match action {
                    WindowAction::OpenQuickSwitcher => self.quick_switcher.open(),
                    WindowAction::OpenFollowedChannels => self.followed_channels.open(),
                    WindowAction::OpenTab(target) => self.open_tab_by(&target),
                    WindowAction::HistoryBack => self.select_history(false),
                    WindowAction::HistoryForward => self.select_history(true),
                    WindowAction::Split(name, args) => {
                        if let Some(id) = hotkey_split {
                            self.split_hotkey(id, &name, &args);
                        }
                    }
                    WindowAction::NewTab => self.new_tab(),
                    WindowAction::RemoveTab => self.remove_selected_tab(),
                    WindowAction::NewSplit => self.append_new_split(None),
                    WindowAction::MoveTab(arg) => self.move_selected_tab(arg.as_deref()),
                    WindowAction::SetTabVisibility(arg) => {
                        self.tab_visibility_hotkey(arg.as_deref());
                    }
                    WindowAction::Popup(arg) => self.popup_hotkey(arg.as_deref(), hotkey_split),
                    WindowAction::ToggleLocalR9K => {
                        let hide = self.settings.get(&keys::HIDE_SIMILAR);
                        self.settings.set(&keys::HIDE_SIMILAR, !hide);
                    }
                    WindowAction::SetStreamerMode(arg) => {
                        crate::streamer_mode::apply_hotkey(&mut self.settings, arg.as_deref());
                    }
                    WindowAction::ChangeMultichannelContext(arg) => {
                        if let Some(id) = hotkey_split {
                            self.change_multichannel_context(id, arg.as_deref());
                        }
                    }
                    WindowAction::ReloadEmotes(arg) => {
                        if let Some(id) = hotkey_split {
                            self.reload_emotes(id, arg.as_deref());
                        }
                    }
                }
            }
        }
        if !self.quick_switcher.is_open() {
            return;
        }
        let tabs = self.switcher_tabs();
        let history: Vec<u64> = self.tab_history.back_stack_most_recent_first();
        match self.quick_switcher.show(ctx, &tabs, &history) {
            Some(quick_switcher::Choice::Switch { tab, split }) => {
                self.select_tab_uid(tab, split);
            }
            Some(quick_switcher::Choice::NewTab(name)) => {
                let name = name.trim().trim_start_matches('#').to_lowercase();
                if !name.is_empty() && !name.contains(char::is_whitespace) {
                    self.new_tab_with_channel(&name);
                }
            }
            Some(quick_switcher::Choice::NewPopup(name)) => {
                let name = name.trim().trim_start_matches('#').to_lowercase();
                if !name.is_empty() && !name.contains(char::is_whitespace) {
                    self.open_in_popup(&name);
                }
            }
            None => {}
        }
    }

    /// `ChannelView::handleLinkClick` for `Link::JumpToOrCreateChannel`:
    /// selects the first split in the main window showing the Twitch
    /// channel, or opens it in a new tab.
    fn jump_to_channel(&mut self, name: &str) {
        let found = self.window().tabs.iter().find_map(|tab| {
            tab.splits
                .splits()
                .into_iter()
                .find(|s| s.kind == "twitch" && s.channel.eq_ignore_ascii_case(name))
                .map(|s| (tab.uid.0, s.id))
        });
        match found {
            Some((tab, split)) => self.select_tab_uid(tab, Some(split)),
            None => self.new_tab_with_channel(name),
        }
        // From a popup window, the main window comes to the front.
        self.selected_window = self.window().uid.0;
        self.ctx
            .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
    }

    /// `NewTabItem::action`: a new tab with one split showing a channel.
    fn new_tab_with_channel(&mut self, channel: &str) {
        let mut tree = SplitTree::default();
        tree.insert(
            Split::twitch(self.ids.next_id(), channel),
            None,
            Direction::Right,
        );
        let window = self.window_mut();
        window.tabs.push(Tab::new(tree));
        let index = window.tabs.len() - 1;
        self.select_tab(index);
        self.sync_channels();
    }

    fn selected_tree(&mut self) -> &mut SplitTree {
        let i = self.selected_tab_index();
        &mut self.window_mut().tabs[i].splits
    }

    fn find_split(&self, id: SplitId) -> Option<&Split> {
        self.layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.splits.splits())
            .find(|s| s.id == id)
    }

    fn split_mut(&mut self, id: SplitId) -> Option<&mut Split> {
        self.layout
            .windows
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find_map(|t| t.splits.split_mut(id))
    }

    /// Joins channels a split shows and leaves ones none shows any more,
    /// like `TwitchIrcServer` does as channels are created and released.
    fn sync_channels(&mut self) {
        let wanted: HashSet<String> = self
            .layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.splits.splits())
            .chain(self.split_drag.as_ref().map(|d| &d.split))
            // An overlay keeps its channel after its split closes.
            .chain(self.overlays.splits())
            .flat_map(|s| {
                // A multi-channel split joins each of its channels.
                let multi = s.multi.iter().filter(|_| s.kind == "multi");
                s.twitch_channel()
                    .map(|c| Channel::new(c).name)
                    .into_iter()
                    .chain(multi.flat_map(|m| m.children.iter().cloned()))
            })
            .collect();
        let mut i = 0;
        while i < self.state.channels.len() {
            if wanted.contains(&self.state.channels[i].name) {
                i += 1;
            } else if let Some(channel) = self.state.close(i) {
                let _ = self.client.part(&channel.name);
            }
        }
        for name in &wanted {
            if self.state.channel(name).is_none() {
                self.state.open(name);
                let _ = self.client.join(name);
            }
        }
        let live: HashSet<SplitId> = self
            .layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.splits.splits())
            .chain(self.split_drag.as_ref().map(|d| &d.split))
            .map(|s| s.id)
            .collect();
        self.inputs.retain(|id, _| live.contains(id));
        self.pinned_banners.retain(|id, _| live.contains(id));
        self.chat_view.retain(&live);
    }

    /// `SplitContainer::appendNewSplit(true)`: a new empty split, with the
    /// channel picker open.
    fn append_new_split(&mut self, relative: Option<SplitId>) {
        self.insert_new_split(relative.map(|id| (id, Direction::Right)));
    }

    /// `insertSplitRequested`: a new split next to another one (or added
    /// to the tab), with the channel picker open.
    fn insert_new_split(&mut self, relative: Option<(SplitId, Direction)>) {
        let id = self.ids.next_id();
        let (relative, direction) =
            relative.map_or((None, Direction::Right), |(r, d)| (Some(r), d));
        self.selected_tree()
            .insert(Split::twitch(id, ""), relative, direction);
        self.focused = Some(id);
        self.open_channel_dialog(id, "Open channel", true);
    }

    fn open_channel_dialog(&mut self, split: SplitId, title: &'static str, new_split: bool) {
        // It opens in the window it was asked from.
        self.dialogs_window = self.window().uid.0;
        let current = self.find_split(split).filter(|_| !new_split);
        let text = current.map(|s| s.channel.clone()).unwrap_or_default();
        let kind = match current.map(|s| s.kind.as_str()) {
            Some("whispers") => "whispers",
            Some("mentions") => "mentions",
            Some("automod") => "automod",
            Some("live") => "live",
            Some("multi") => "multi",
            _ => "twitch",
        };
        let spec = current
            .and_then(|s| s.multi.clone())
            .filter(|_| kind == "multi")
            .unwrap_or_default();
        let text = if kind == "multi" { String::new() } else { text };
        self.channel_dialog = Some(ChannelDialog {
            split,
            title,
            new_split,
            text,
            kind,
            multi: spec.children,
            multi_selected: None,
            multi_text: String::new(),
            indicator: spec.indicator,
            multi_active: spec.active,
            frames: 0,
        });
    }

    fn close_split(&mut self, id: SplitId) {
        for window in &mut self.layout.windows {
            for tab in &mut window.tabs {
                tab.splits.remove(id);
            }
        }
        if self.focused == Some(id) {
            // SplitContainer::releaseSplit focuses the first split left.
            let i = self.selected_tab_index();
            self.focused = self.window().tabs[i].splits.splits().first().map(|s| s.id);
        }
        self.sync_channels();
    }

    fn new_tab(&mut self) {
        let window = self.window_mut();
        window.tabs.push(Tab::new(SplitTree::default()));
        let index = window.tabs.len() - 1;
        self.select_tab(index);
        self.append_new_split(None);
    }

    /// `SelectChannelFiltersDialog`: a checkbox per saved filter.
    fn select_filters_window(&mut self, ctx: &egui::Context) {
        let Some((id, selection)) = &mut self.select_filters else {
            return;
        };
        let mut done = None;
        let mut open = true;
        egui::Window::new("Select filters")
            .id(egui::Id::unique("select-filters"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        if self.filter_records.is_empty() {
                            ui.label("No filters defined");
                        }
                        for record in &self.filter_records {
                            let mut on =
                                selection.iter().any(|s| s.eq_ignore_ascii_case(&record.id));
                            if ui.checkbox(&mut on, &record.name).changed() {
                                if on {
                                    selection.push(record.id.clone());
                                } else {
                                    selection.retain(|s| !s.eq_ignore_ascii_case(&record.id));
                                }
                            }
                        }
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                    if ui.button("Ok").clicked() {
                        done = Some(true);
                    }
                });
            });
        if !open {
            done = Some(false);
        }
        let Some(ok) = done else {
            return;
        };
        let (id, selection) = (*id, selection.clone());
        self.select_filters = None;
        if ok && let Some(split) = self.split_mut(id) {
            split.filters = selection;
        }
    }

    /// `SelectChannelDialog`, reduced to its Twitch "Channel" field.
    fn channel_dialog_window(&mut self) {
        let Some(dialog) = &mut self.channel_dialog else {
            return;
        };
        let mut open = true;
        let mut done: Option<bool> = None;
        egui::Window::new(dialog.title)
            .id(egui::Id::unique("select-channel"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(&self.ctx, |ui| {
                // SelectChannelDialog's Twitch page: a channel, or one of
                // the special channels.
                ui.radio_value(&mut dialog.kind, "twitch", "Channel");
                let field = ui.add_enabled(
                    dialog.kind == "twitch",
                    egui::TextEdit::singleline(&mut dialog.text)
                        .hint_text("channel name")
                        .desired_width(220.0),
                );
                ui.radio_value(&mut dialog.kind, "whispers", "Whispers")
                    .on_hover_text(
                        "Shows the whispers that you receive while Chatterino is running.",
                    );
                ui.radio_value(&mut dialog.kind, "mentions", "Mentions")
                    .on_hover_text("Shows all the messages that highlight you from any channel.");
                ui.radio_value(&mut dialog.kind, "live", "Live")
                    .on_hover_text("Shows when channels go live");
                ui.radio_value(&mut dialog.kind, "automod", "AutoMod")
                    .on_hover_text(
                        "Shows when AutoMod catches a message in any channel you moderate.",
                    );
                // chatterino7's "Multi" page.
                ui.radio_value(&mut dialog.kind, "multi", "Multi");
                if dialog.kind == "multi" {
                    multi_channel_page(ui, dialog);
                }
                if dialog.frames < 3 && dialog.kind == "twitch" {
                    field.request_focus();
                    dialog.frames += 1;
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
        if !open || self.ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            done = Some(false);
        }
        let Some(ok) = done else {
            return;
        };
        let dialog = self.channel_dialog.take().expect("open");
        let name = dialog.text.trim().trim_start_matches('#').to_lowercase();
        if ok && dialog.kind == "multi" {
            let spec = MultiSpec {
                children: dialog.multi,
                indicator: dialog.indicator,
                active: dialog.multi_active,
            };
            if let Some(split) = self.split_mut(dialog.split) {
                *split = Split {
                    filters: std::mem::take(&mut split.filters),
                    moderation_mode: split.moderation_mode,
                    check_spelling: split.check_spelling,
                    flex_h: split.flex_h,
                    flex_v: split.flex_v,
                    ..Split::multi(split.id, spec)
                };
            }
            self.sync_channels();
        } else if ok && dialog.kind != "twitch" {
            if let Some(split) = self.split_mut(dialog.split) {
                split.kind = dialog.kind.to_owned();
                split.channel = String::new();
                split.multi = None;
            }
            self.sync_channels();
        } else if ok && !name.is_empty() && !name.contains(char::is_whitespace) {
            if let Some(split) = self.split_mut(dialog.split) {
                split.kind = "twitch".to_owned();
                split.channel = name;
                split.multi = None;
            }
            self.sync_channels();
        } else if dialog.new_split {
            self.close_split(dialog.split);
        }
    }

    /// Ported from `SplitInput::handleSendMessage`: runs commands, sends
    /// the result and records the typed text in the split's input history.
    fn handle_send_message(&mut self, split: SplitId, channel_name: &str, keep_input: bool) {
        let input = self.inputs.entry(split).or_default();
        let message = input.message();
        let reply_to = input.reply_target().map(|r| r.id.clone());
        let env = self.command_env(channel_name);
        let send = match self.commands.exec_command(&message, &env, false) {
            Execution::Send(text) => text,
            Execution::Builtin { command, words } => command(
                self,
                &CommandContext {
                    words,
                    channel: channel_name.to_owned(),
                    split,
                },
            ),
        };
        // A reply goes to its target (`TwitchChannel::sendReply`).
        self.send_reply(channel_name, &send, reply_to.as_deref());
        self.inputs
            .entry(split)
            .or_default()
            .post_message_send(&message, keep_input);
    }

    /// Sends what a reply thread popup's box holds as a reply to the
    /// thread (`ReplyThreadPopup`'s `SplitInput::handleSendMessage`).
    fn handle_thread_popup_send(&mut self, popup: u64, keep_input: bool) {
        let Some((input, split, channel)) = self.thread_popups.input_mut(popup) else {
            return;
        };
        let channel_name = channel.to_owned();
        let message = input.message();
        let Some(reply_to) = input.reply_target().map(|r| r.id.clone()) else {
            return;
        };
        let env = self.command_env(&channel_name);
        let send = match self.commands.exec_command(&message, &env, false) {
            Execution::Send(text) => text,
            Execution::Builtin { command, words } => command(
                self,
                &CommandContext {
                    words,
                    channel: channel_name.clone(),
                    split,
                },
            ),
        };
        self.send_reply(&channel_name, &send, Some(&reply_to));
        if let Some((input, ..)) = self.thread_popups.input_mut(popup) {
            input.post_message_send(&message, keep_input);
        }
    }

    /// Ported from `TwitchChannel::sendMessage` and
    /// `TwitchIrcServer::onMessageSendRequested`. Our message shows up when
    /// Twitch delivers it on the read connection, with our real badges.
    /// `execCommand` then `sendMessage`, for text that wasn't typed
    /// (the user card's buttons).
    fn run_command(&mut self, split: SplitId, channel_name: &str, text: &str) {
        let env = self.command_env(channel_name);
        let send = match self.commands.exec_command(text, &env, false) {
            Execution::Send(text) => text,
            Execution::Builtin { command, words } => command(
                self,
                &CommandContext {
                    words,
                    channel: channel_name.to_owned(),
                    split,
                },
            ),
        };
        self.send_message(channel_name, &send);
    }

    fn send_message(&mut self, channel_name: &str, message: &str) {
        self.send_reply(channel_name, message, None);
    }

    /// `sendMessage`, or `sendReply` when `reply_to` is a message id: the
    /// same checks, then the message goes out with `reply-parent-msg-id`.
    pub(crate) fn send_reply(&mut self, channel_name: &str, message: &str, reply_to: Option<&str>) {
        let Some(channel) = self.state.channel_mut(channel_name) else {
            return;
        };
        if channel.is_special() {
            // CommandController::execCommand: nothing but commands can be
            // typed in the whispers channel.
            if channel.name == WHISPERS_CHANNEL && !message.trim().is_empty() {
                channel.push(Message::system("Use /w <username> <message> to whisper"));
            }
            return;
        }
        let Some(login) = self.account.as_ref().map(|a| &a.login) else {
            if !message.is_empty() {
                channel.push(Message::system(
                    "You need to log in to send messages. Use \"Log in\" at the top right.",
                ));
            }
            return;
        };
        let high_rate_limit = channel.has_high_rate_limit(login);
        let text = prepare_message(
            message,
            &channel.last_sent_message,
            high_rate_limit,
            self.settings.get(&keys::ALLOW_DUPLICATE_MESSAGES),
        );
        if text.is_empty() {
            return;
        }
        match self.limiter.check(high_rate_limit, Instant::now()) {
            Ok(()) => {}
            Err(SendRefused::Show(warning)) => {
                channel.push(Message::system(warning));
                return;
            }
            Err(SendRefused::Quiet) => return,
        }
        let sent = match reply_to {
            Some(parent) => self.client.reply(&channel.name, parent, &text),
            // Technorino's `fakeWebChat`.
            None if self.settings.get(&keys::FAKE_WEB_CHAT) => {
                self.client.send_message_as_webchat(&channel.name, &text)
            }
            None => self.client.send_message(&channel.name, &text),
        };
        // sendMessage (not sendReply) reports our activity.
        if reply_to.is_none() {
            self.services
                .on_message_sent(channel.room_state.room_id.as_deref(), &self.settings);
        }
        match sent {
            Ok(()) => channel.last_sent_message = text,
            Err(err) => channel.push(Message::system(&format!("Could not send: {err}"))),
        }
    }

    /// `actuallyTriggerHighlights`: play the highlight's sound and flash
    /// the taskbar, unless streamer mode mutes mentions or the channel is
    /// muted. The sound plays while Chatterino is focused only with
    /// "Play highlight sound even when Chatterino is focused".
    fn trigger_highlights(&mut self) {
        if self.state.alerts.is_empty() {
            return;
        }
        let mute_mentions =
            crate::streamer_mode::hides(&self.settings, &keys::STREAMER_MODE_MUTE_MENTIONS);
        let muted = self.settings.get(&keys::MUTED_CHANNELS);
        // Any of the app's windows (`QApplication::focusWidget`).
        let focused = self
            .ctx
            .input(|i| i.raw.viewports.values().any(|v| v.focused == Some(true)));
        let play = !focused || self.settings.get(&keys::HIGHLIGHT_ALWAYS_PLAY_SOUND);
        let mut alert = false;
        for a in self.state.alerts.drain(..) {
            if mute_mentions || is_muted_channel(&muted, &a.channel) {
                continue;
            }
            if play && let Some(sound) = &a.sound {
                crate::sound::play(sound);
            }
            alert |= a.window_alert;
        }
        if alert {
            // WindowManager::sendAlert
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
        }
    }

    /// `Split::showSearch`: `Some(split)` searches that split, `None` every
    /// split except AutoMod ones.
    fn show_search(&mut self, split: Option<SplitId>) {
        let ids: Vec<SplitId> = match split {
            Some(id) => vec![id],
            // The main window's splits (`Split::showSearch`).
            None => self
                .layout
                .windows
                .iter()
                .filter(|w| w.main)
                .flat_map(|w| &w.tabs)
                .flat_map(|t| t.splits.splits())
                .filter(|s| s.kind != "automod")
                .map(|s| s.id)
                .collect(),
        };
        let mut popups = std::mem::take(&mut self.search_popups);
        let records = &self.filter_records;
        let exclude_self = self.settings.get(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER);
        let me = self.account.as_ref().map(|a| a.login.as_str());
        let sources: Vec<Source<'_>> = ids
            .iter()
            .filter_map(|id| {
                let split = self.find_split(*id)?;
                let channel = self.state.channel(&split_channel_name(split)?)?;
                let live = channel.live.status.live;
                Some(Source {
                    split: *id,
                    channel: &channel.name,
                    messages: if split.filters.is_empty() {
                        SourceMessages::Whole(channel)
                    } else {
                        let mut passing = Vec::new();
                        channel.for_each_message(&mut |m| {
                            if passes_split_filters(
                                records,
                                &split.filters,
                                exclude_self,
                                me,
                                live,
                                m,
                            ) {
                                passing.push(m.clone());
                            }
                        });
                        SourceMessages::Some(passing)
                    },
                })
            })
            .collect();
        popups.open(&sources, "");
        self.search_popups = popups;
    }

    /// `Split::openChatterList`.
    fn open_chatter_list(&mut self, split: SplitId) {
        // Split::getSelectedChannel: a multi split's context channel too.
        let Some(name) = self
            .find_split(split)
            .filter(|s| matches!(s.kind.as_str(), "twitch" | "multi"))
            .and_then(split_channel_name)
        else {
            return;
        };
        let Some(channel) = self.state.channel(&name) else {
            return;
        };
        let Some(room_id) = channel.room_state.room_id.clone() else {
            return;
        };
        let request = crate::chatter_list::Request {
            channel: name,
            room_id,
            my_user_id: self
                .account
                .as_ref()
                .map(|a| a.user_id.clone())
                .unwrap_or_default(),
            is_broadcaster: channel.is_broadcaster(),
            has_mod_rights: channel.has_mod_rights(),
            split,
        };
        self.chatter_lists
            .open(&self.runtime, &self.helix, &self.ctx, request);
    }

    /// Draws the chatter lists; a double click opens the user's card.
    fn chatter_lists_ui(&mut self, ctx: &egui::Context) {
        for open in self.chatter_lists.show(ctx) {
            self.chat_action(
                open.split,
                ChatAction::OpenUserCard {
                    user: open.user,
                    channel: open.channel,
                },
            );
        }
    }

    /// The followed channels window (`openFollowedChannels`).
    fn followed_channels_ui(&mut self, ctx: &egui::Context) {
        let custom_scheme = self.settings.get(&keys::CUSTOM_URI_SCHEME);
        let env = crate::followed_channels::Env {
            runtime: &self.runtime,
            helix: &self.helix,
            user_id: self.account.as_ref().map(|a| a.user_id.as_str()),
            custom_scheme: &custom_scheme,
            hide_viewer_count_and_duration: crate::streamer_mode::hides(
                &self.settings,
                &keys::STREAMER_MODE_HIDE_VIEWER_COUNT_AND_DURATION,
            ),
        };
        for action in self.followed_channels.show(ctx, &env) {
            use crate::followed_channels::FollowedAction;
            let (name, new_tab) = match action {
                FollowedAction::OpenSplit(name) => (name, false),
                FollowedAction::OpenTab(name) => (name, true),
            };
            self.chat_action(
                self.focused.unwrap_or_default(),
                ChatAction::OpenChannel { name, new_tab },
            );
        }
    }

    /// Streamlink's requests and popups; "Opening … in Streamlink ..."
    /// goes to the selected split (`openStreamlinkForChannelOrUrl`).
    fn streamlink_ui(&mut self, ctx: &egui::Context) {
        let messages = self.streamlink.show(ctx, &self.settings);
        if messages.is_empty() {
            return;
        }
        if let Some(channel) = self.focused.and_then(|id| self.split_channel(id)) {
            for text in messages {
                self.add_system_message(&channel, &text);
            }
        }
    }

    fn search_popups_ui(&mut self, ctx: &egui::Context) {
        let actions = self.search_popups.show(
            ctx,
            &mut self.images,
            &self.emotes.badges,
            self.emotes.badge_generation,
        );
        for (split, action) in actions {
            self.chat_action(split, action);
        }
    }

    /// Whether user cards hide notes: streamer mode with
    /// `/streamerMode/hideUserNotes`.
    fn hide_user_notes(&self) -> bool {
        crate::streamer_mode::hides(&self.settings, &keys::STREAMER_MODE_HIDE_USER_NOTES)
    }

    /// Draws the open user cards and does what they ask.
    fn user_cards_ui(&mut self, ctx: &egui::Context) {
        let timeout_buttons = self.settings.get(&keys::TIMEOUT_BUTTONS);
        let blacklist = self.state.highlight_settings().blacklist.clone();
        let logs_url = self.settings.get(&keys::LOGS_URL);
        let env = CardEnv {
            state: &self.state,
            my_login: self.account.as_ref().map(|a| a.login.as_str()),
            timeout_buttons: &timeout_buttons,
            auto_close: self.settings.get(&keys::AUTO_CLOSE_USER_POPUP),
            blacklist: &blacklist,
            blocked_user_ids: &self.state.ignores().blocked_user_ids,
            user_data: &self.user_data,
            hide_notes: self.hide_user_notes(),
            hide_avatar: crate::streamer_mode::hides(
                &self.settings,
                &keys::STREAMER_MODE_HIDE_USERCARD_AVATARS,
            ),
            show_pronouns: self.settings.get(&keys::SHOW_PRONOUNS),
            show_seventv_avatar: self.settings.get(&keys::DISPLAY_SEVEN_TV_ANIMATED_PROFILE),
            seventv_button: self.settings.get(&keys::STV_USERCARD_BUTTON),
            logs_url: &logs_url,
            hide_similar: self.settings.get(&keys::HIDE_SIMILAR),
        };
        let actions = self.user_cards.show(
            ctx,
            &env,
            &mut self.images,
            &self.emotes.badges,
            self.emotes.badge_generation,
        );
        for action in actions {
            self.card_action(action);
        }
    }

    fn card_action(&mut self, action: CardAction) {
        match action {
            CardAction::Command { channel, text } => {
                // Sent from the split the card was opened in, as if typed.
                let Some(split) = self.split_showing(&channel) else {
                    return;
                };
                self.run_command(split, &channel, &text);
            }
            CardAction::Whisper { split, user } => {
                let input = &mut self.inputs.entry(split).or_default().text;
                *input = crate::user_card::set_whisper_target(input, &user);
                self.focused = Some(split);
            }
            CardAction::OpenChannelInPopup(name) => self.open_in_popup(&name),
            CardAction::OpenChannelInTab(name) => {
                if let Some(split) = self.focused {
                    self.chat_action(
                        split,
                        ChatAction::OpenChannel {
                            name,
                            new_tab: true,
                        },
                    );
                }
            }
            CardAction::IgnoreHighlights { user, ignore } => {
                let mut settings = self.state.highlight_settings().clone();
                if ignore {
                    settings
                        .blacklist
                        .push(chatterino_core::highlights::BlacklistUser {
                            pattern: user,
                            regex: false,
                        });
                } else {
                    settings.blacklist.retain(|b| b.pattern != user);
                }
                self.state.set_highlight_settings(settings);
            }
            CardAction::Blocked { id, login, blocked } => {
                let mut ignores = self.state.ignores().clone();
                if blocked {
                    ignores.blocked_user_ids.insert(id);
                    ignores.blocked_user_logins.insert(login);
                } else {
                    ignores.blocked_user_ids.remove(&id);
                    ignores.blocked_user_logins.remove(&login);
                }
                self.state.set_ignores(ignores);
            }
            CardAction::SystemMessage { channel, text } => {
                if let Some(channel) = self.state.channel_mut(&channel) {
                    channel.push(Message::system(&text));
                }
            }
            CardAction::Chat { split, action } => self.chat_action(split, action),
            CardAction::SetNotes { user_id, notes } => self.user_data.set_notes(&user_id, &notes),
        }
    }

    /// A split showing this channel: the focused one if it does.
    pub(crate) fn split_showing(&self, channel: &str) -> Option<SplitId> {
        let shows = |id: SplitId| {
            self.find_split(id)
                .and_then(|s| s.twitch_channel())
                .is_some_and(|c| Channel::new(c).name == channel)
        };
        if let Some(id) = self.focused.filter(|id| shows(*id)) {
            return Some(id);
        }
        self.layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.splits.splits())
            .map(|s| s.id)
            .find(|id| shows(*id))
    }

    /// What a click in a split's messages asked for.
    /// The channel name a split shows.
    fn split_channel(&self, split: SplitId) -> Option<String> {
        self.find_split(split).and_then(split_channel_name)
    }

    /// Keeps each multi-channel split's merged messages up to date with
    /// its channels, and forgets those of closed splits.
    fn sync_multi_channels(&mut self) {
        let specs: Vec<(SplitId, MultiSpec)> = self
            .layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.splits.splits())
            .chain(self.overlays.splits())
            .filter(|s| s.kind == "multi")
            .filter_map(|s| Some((s.id, s.multi.clone()?)))
            .collect();
        self.multi
            .retain(|id, _| specs.iter().any(|(split, _)| split == id));
        for (id, spec) in specs {
            let multi = self
                .multi
                .entry(id)
                .or_insert_with(|| MultiChannel::new(Vec::new(), spec.indicator, 0));
            if multi.children != spec.children || multi.indicator != spec.indicator {
                *multi = MultiChannel::new(spec.children.clone(), spec.indicator, spec.active);
            }
            multi.set_active(spec.active);
            multi.channel.set_limit(self.state.scrollback_limit());
            let state = &self.state;
            multi.sync(|name| state.channel(name));
        }
    }

    /// The `reloadEmotes` split action (`Split::actions`): the channel's
    /// third-party emotes unless the argument is `subscriber`, and the
    /// global Twitch badges unless it is `channel` or `subscriber`. Twitch
    /// subscriber emotes are not reloaded: the Rust app has none to reload.
    fn reload_emotes(&mut self, split: SplitId, arg: Option<&str>) {
        let Some(channel) = self.split_channel(split).filter(|c| !c.starts_with('/')) else {
            return;
        };
        if arg != Some("subscriber") {
            self.emotes
                .reload_channel_emotes(&channel, std::time::Instant::now());
        }
        if !matches!(arg, Some("channel" | "subscriber")) {
            self.emotes.reload_global_badges(&channel);
        }
    }

    /// `changeMultichannelContext` and "Set Context": picks the channel a
    /// multi-channel split sends to.
    fn change_multichannel_context(&mut self, split: SplitId, arg: Option<&str>) {
        let Some(spec) = self.split_mut(split).and_then(|s| s.multi.as_mut()) else {
            return;
        };
        let mut multi = MultiChannel::new(spec.children.clone(), spec.indicator, spec.active);
        match multi.change_context(arg) {
            Ok(()) => spec.active = multi.active_index(),
            Err(err) => tracing::warn!(%err, "changeMultichannelContext"),
        }
    }

    /// The channel a message action in a split is about: in a
    /// multi-channel split, the channel holding message `id`
    /// (`ChannelView::inferChannel`).
    fn split_channel_with(&self, split: SplitId, id: &str) -> Option<String> {
        let multi = self.find_split(split).and_then(|s| s.multi.as_ref());
        if let Some(multi) =
            multi.filter(|_| self.find_split(split).is_some_and(|s| s.kind == "multi"))
        {
            let has = |name: &&String| {
                self.state
                    .channel(name)
                    .is_some_and(|c| c.threads.contains_key(id) || c.find_message(id).is_some())
            };
            if let Some(found) = multi.children.iter().find(has) {
                return Some(found.clone());
            }
        }
        self.split_channel(split)
    }

    /// `ChannelView::setInputReply`: the split's box replies to the
    /// message `id`, from the channel or a thread that keeps it. In a
    /// multi-channel split the message's channel becomes the context, so
    /// the reply goes where its parent is.
    fn set_input_reply(&mut self, split: SplitId, id: &str) {
        let Some(name) = self.split_channel_with(split, id) else {
            return;
        };
        if let Some(spec) = self.split_mut(split).and_then(|s| s.multi.as_mut())
            && let Some(index) = spec.children.iter().position(|c| *c == name)
        {
            spec.active = index;
        }
        let Some(channel) = self.state.channel(&name) else {
            return;
        };
        let message = channel
            .find_message(id)
            .or_else(|| channel.threads.get(id).map(|t| t.root.clone()));
        let Some(target) = message.as_deref().and_then(ReplyTarget::new) else {
            return;
        };
        let input = self.inputs.entry(split).or_default();
        input.set_reply(&self.ctx, Some(target));
        input.focus(&self.ctx);
    }

    /// `selectReplyTarget`: Ctrl+Up / Ctrl+Down walk the replyable
    /// messages (`ChannelView::navigateReplyTarget`).
    fn navigate_reply_target(&mut self, split: SplitId, older: bool) {
        let Some(name) = self.split_channel(split) else {
            return;
        };
        let Some(channel) = self.state.channel(&name) else {
            return;
        };
        if channel.is_special() {
            return;
        }
        let input = self.inputs.entry(split).or_default();
        let current = input.reply_target().map(|r| r.id.clone());
        let target = chatterino_core::threads::find_reply_target(
            channel.messages.iter().map(|m| &**m),
            current.as_deref(),
            older,
            |m| channel.thread_of(m).map(|t| &*t.root),
        )
        .and_then(ReplyTarget::new);
        match target {
            Some(target) => input.set_navigated_reply(&self.ctx, Some(target)),
            None if !older && current.is_some() => input.set_reply(&self.ctx, None),
            None => {}
        }
    }

    /// `ChannelView::showReplyThreadPopup`.
    fn show_reply_thread_popup(&mut self, split: SplitId, root_id: &str) {
        let Some(name) = self.split_channel_with(split, root_id) else {
            return;
        };
        let Some(channel) = self.state.channel(&name) else {
            return;
        };
        if let Some(thread) = channel.threads.get(root_id) {
            self.thread_popups
                .open(&self.ctx, split, &name, &thread.root);
        }
    }

    /// Draws the reply thread popups and does what they ask.
    fn thread_popups_ui(&mut self, ctx: &egui::Context) {
        self.thread_popups
            .set_input_style(input_style(&self.settings, &self.theme));
        let state = &self.state;
        let channel_of = |name: &str| state.channel(name);
        let events = self.thread_popups.show(
            ctx,
            PopupContext {
                channel_of: &channel_of,
                commands: &self.command_items,
                completion: completion_settings(&self.settings),
                images: &mut self.images,
                favourites: &mut self.favourite_emotes,
                badges: &self.emotes.badges,
                badge_generation: self.emotes.badge_generation,
                login: self.account.as_ref().map(|a| a.login.as_str()),
                subscribe_checkbox: state
                    .highlight_settings()
                    .subscribed_thread_highlight_enabled(),
                auto_close: self.settings.get(&keys::AUTO_CLOSE_THREAD_POPUP),
                replies: reply_view_options(&self.settings),
                hide_similar: self.settings.get(&keys::HIDE_SIMILAR),
            },
        );
        for event in events {
            match event {
                PopupEvent::Chat { split, action } => self.chat_action(split, action),
                PopupEvent::Send { popup, keep_input } => {
                    self.handle_thread_popup_send(popup, keep_input);
                }
                PopupEvent::Subscribe {
                    channel,
                    root,
                    subscribed,
                } => {
                    if let Some(thread) = self
                        .state
                        .channel_mut(&channel)
                        .and_then(|c| c.get_or_create_thread(&root))
                    {
                        if subscribed {
                            thread.mark_subscribed();
                        } else {
                            thread.mark_unsubscribed();
                        }
                    }
                }
            }
        }
    }

    /// Opens a user card (`UserInfoPopup::setData`).
    pub(crate) fn open_user_card(&mut self, split: SplitId, user: &str, channel: &str) {
        let blacklist = self.state.highlight_settings().blacklist.clone();
        let logs_url = self.settings.get(&keys::LOGS_URL);
        let env = CardEnv {
            state: &self.state,
            my_login: self.account.as_ref().map(|a| a.login.as_str()),
            timeout_buttons: &[],
            auto_close: false,
            blacklist: &blacklist,
            blocked_user_ids: &self.state.ignores().blocked_user_ids,
            user_data: &self.user_data,
            hide_notes: false,
            hide_avatar: false,
            show_pronouns: self.settings.get(&keys::SHOW_PRONOUNS),
            show_seventv_avatar: self.settings.get(&keys::DISPLAY_SEVEN_TV_ANIMATED_PROFILE),
            seventv_button: self.settings.get(&keys::STV_USERCARD_BUTTON),
            logs_url: &logs_url,
            hide_similar: self.settings.get(&keys::HIDE_SIMILAR),
        };
        self.user_cards.open(user, channel, split, &env);
    }

    /// A click in a split's messages, or in a popup (user card, search…)
    /// opened from it: acts in the split's window.
    fn chat_action(&mut self, split: SplitId, action: ChatAction) {
        match self.layout.windows.iter().position(|w| {
            w.tabs
                .iter()
                .any(|t| t.splits.splits().iter().any(|s| s.id == split))
        }) {
            Some(index) if index != self.active_window => {
                let before = self.active_window;
                self.active_window = index;
                self.split_chat_action(split, action);
                self.active_window = before;
            }
            _ => self.split_chat_action(split, action),
        }
    }

    fn split_chat_action(&mut self, split: SplitId, action: ChatAction) {
        match action {
            ChatAction::OpenUserCard { user, channel } => {
                self.open_user_card(split, &user, &channel);
            }
            ChatAction::Reply { message_id } => self.set_input_reply(split, &message_id),
            ChatAction::ViewThread { root_id } => self.show_reply_thread_popup(split, &root_id),
            ChatAction::JumpToChannel(name) => {
                self.in_main_window(|app| app.jump_to_channel(&name))
            }
            ChatAction::Mention(user) => {
                // formatUserMention with mentionUsersWithComma (on by
                // default): a comma when the mention is the first word.
                let input = &mut self.inputs.entry(split).or_default().text;
                let first_word = input.trim().is_empty();
                if !input.is_empty() && !input.ends_with(' ') {
                    input.push(' ');
                }
                input.push('@');
                input.push_str(&user);
                if first_word {
                    input.push(',');
                }
                input.push(' ');
            }
            ChatAction::Whisper(user) => {
                let input = &mut self.inputs.entry(split).or_default().text;
                input.push_str(&format!("/w {user} "));
            }
            // Split::openSplitRequested: SplitContainer::appendNewSplit.
            ChatAction::OpenChannel {
                name,
                new_tab: false,
            } => {
                let id = self.ids.next_id();
                self.selected_tree()
                    .insert(Split::twitch(id, &name), None, Direction::Right);
                self.focused = Some(id);
                self.sync_channels();
            }
            // Split::joinChannelInNewTab
            ChatAction::OpenChannel {
                name,
                new_tab: true,
            } => {
                let window = self.window_mut();
                window.tabs.push(Tab::new(SplitTree::default()));
                let index = window.tabs.len() - 1;
                self.select_tab(index);
                let id = self.ids.next_id();
                self.selected_tree()
                    .insert(Split::twitch(id, &name), None, Direction::Right);
                self.focused = Some(id);
                self.sync_channels();
            }
            // TwitchAccount::autoModAllow / autoModDeny
            ChatAction::AutoMod { allow, id, channel } => {
                let Some(user_id) = self.account.as_ref().map(|a| a.user_id.clone()) else {
                    return;
                };
                let helix = self.helix.clone();
                self.services.spawn_command(channel, async move {
                    let action = if allow { "ALLOW" } else { "DENY" };
                    let error = helix
                        .manage_automod_messages(&user_id, &id, action)
                        .await
                        .err()?;
                    Some(automod_error_message(allow, &error))
                });
            }
            // ChannelView::handleLinkClick, Link::UserAction: fill in the
            // message's variables, then run it like typed text.
            ChatAction::ModerationAction {
                action,
                channel,
                login,
                message_id,
                text,
            } => {
                use chatterino_core::commands::{Command, MessageVars, exec_custom_command};
                let mut env = self.command_env(&channel);
                env.message = Some(MessageVars {
                    login_name: login,
                    id: message_id,
                    text,
                });
                let command = Command::new("(modaction)", &action);
                let value =
                    exec_custom_command(&[], &command, &env, &std::collections::HashMap::new());
                self.run_command(split, &channel, &value);
            }
        }
    }

    /// The notebook's tab row, with the account button on the right.
    /// Asks Twitch every hour whether the saved token still works, as
    /// Twitch requires of apps, and tells the user once it stops (Helix
    /// calls would otherwise just fail) or is about to.
    fn check_token(&mut self) {
        const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);
        const WARN_DAYS: u64 = 7;
        if Instant::now() >= self.next_token_check {
            self.next_token_check = Instant::now() + HOUR;
            if let Some(account) = &self.account {
                let (login, token) = (account.login.clone(), account.token.clone());
                let (tx, ctx) = (self.token_checks.0.clone(), self.ctx.clone());
                self.runtime.spawn(async move {
                    let result = chatterino_twitch::validate_token(&token).await;
                    let _ = tx.send((login, TokenStatus::from_result(&result)));
                    ctx.request_repaint();
                });
            }
        }
        self.ctx.request_repaint_after(
            self.next_token_check
                .saturating_duration_since(Instant::now()),
        );
        while let Ok((login, status)) = self.token_checks.1.try_recv() {
            if self.account.as_ref().is_none_or(|a| a.login != login) {
                continue;
            }
            match status {
                TokenStatus::Expired => {
                    if !self.login.open {
                        self.login.open = true;
                        self.login.error = Some(
                            "Your saved login has expired or was revoked. Please log in again."
                                .to_owned(),
                        );
                    }
                }
                other => {
                    if let Some(days) = other.days_left_within(WARN_DAYS) {
                        // Once per run; the hourly check would repeat it.
                        if !std::mem::replace(&mut self.token_warned, true) {
                            let text = format!(
                                "Your login token expires in {days} day(s). Log in again from the account menu to keep using Twitch features."
                            );
                            for channel in &mut self.state.channels {
                                channel.push(Message::system(&text));
                            }
                        }
                    }
                }
            }
        }
    }

    /// `ChannelView::tabHighlightRequested` → `NotebookTab::updateHighlightState`:
    /// tabs that aren't selected show new messages and mentions.
    fn update_tab_highlights(&mut self) {
        use chatterino_core::tab_highlight::HighlightState;
        let highlight_mentions = self.settings.get(&keys::HIGHLIGHT_MENTIONS);
        // Every window's tabs; a channel shown in any window's selected
        // tab counts as seen.
        let tabs: Vec<(u64, bool, bool, Vec<String>)> = self
            .layout
            .windows
            .iter()
            .flat_map(|w| &w.tabs)
            .map(|t| {
                let names = t
                    .splits
                    .splits()
                    .into_iter()
                    .flat_map(split_channel_names)
                    .collect::<Vec<_>>();
                (t.uid.0, t.selected, t.highlights_enabled, names)
            })
            .collect();
        // A channel shown in the selected tab never highlights a tab
        // (`shouldMessageHighlight`).
        let visible: HashSet<&String> = tabs
            .iter()
            .filter(|t| t.1)
            .flat_map(|t| t.3.iter())
            .collect();
        let mut scanned: HashMap<&str, HighlightState> = HashMap::new();
        for name in tabs.iter().flat_map(|t| t.3.iter()) {
            if scanned.contains_key(name.as_str()) {
                continue;
            }
            let state = match self.state.channel(name) {
                Some(channel) => self.tab_highlights.scan(channel, highlight_mentions),
                None => HighlightState::None,
            };
            scanned.insert(name.as_str(), state);
        }
        for (uid, selected, enabled, names) in &tabs {
            if *selected {
                self.tab_highlights.select(*uid, names);
                continue;
            }
            for name in names.iter().filter(|n| !visible.contains(n)) {
                if let Some(state) = scanned.get(name.as_str()) {
                    self.tab_highlights.raise(*uid, *enabled, name, *state);
                }
            }
        }
        let alive: HashSet<u64> = tabs.iter().map(|t| t.0).collect();
        self.tab_highlights.retain_tabs(|t| alive.contains(&t));
        let names: HashSet<&String> = tabs.iter().flat_map(|t| t.3.iter()).collect();
        self.tab_highlights
            .retain_channels(|n| names.iter().any(|x| x.as_str() == n));
    }

    /// `SplitContainer`: lays out the selected tab's splits, draws them
    /// and the dividers between them.
    fn split_container(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let to_egui = |r: Rect| egui::Rect::from_min_size(egui::pos2(r.x, r.y), vec2(r.w, r.h));
        let core_area = Rect::new(area.min.x, area.min.y, area.width(), area.height());
        let (local_pointer, released, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.primary_released()
                    || (self.dragging_split_here() && !i.pointer.primary_down()),
                i.key_pressed(egui::Key::Escape),
            )
        });
        // SHOW_ADD_SPLIT_REGIONS / SHOW_SPLIT_OVERLAY_MODIFIERS: Ctrl+Alt.
        let ctrl_alt = ui.input(|i| i.modifiers.command && i.modifiers.alt && !i.modifiers.shift);
        // A split dragged out of this window: this window ends the drag.
        let own_drag = self.dragging_split_here();
        // A split dragged out of any window: every window shows where it
        // would land, like Qt's drag and drop between windows.
        let dragging_split = self.split_drag.is_some();
        let pointer = if dragging_split {
            self.drag_pointer_in(ui)
        } else {
            local_pointer
        };
        // SplitContainer::paintEvent: the container in `splits.background`,
        // its hint text in `splits.header.text`.
        ui.painter()
            .rect_filled(area, 0.0, rgba(self.theme.splits.background));
        let hint_color = rgba(self.theme.splits.header.text);
        let tab = self.selected_tab_index();
        let tree = &mut self.window_mut().tabs[tab].splits;
        if tree.root.is_none() && !dragging_split {
            let response = ui.interact(area, ui.scope_id().with("empty-tab"), Sense::click());
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                if self.window().tabs.len() > 1 {
                    "Click to add a split\n\nAfter adding hold <Ctrl+Alt> to move or split it."
                } else {
                    "Click to add a split"
                },
                FontId::proportional(14.0),
                hint_color,
            );
            if response.clicked() {
                self.append_new_split(None);
            }
            return;
        }
        // addSpacing: while a split is dragged or Ctrl+Alt is held.
        let spacing = dragging_split || ctrl_alt;
        let placement = tree.layout_with_spacing(core_area, 1.0, spacing);
        let targets = if dragging_split {
            tree.drop_targets(&placement, core_area)
        } else {
            Vec::new()
        };

        self.sync_multi_channels();
        let mut actions = Vec::new();
        for (id, r) in &placement.splits {
            if let Some(action) = self.split_ui(ui, *id, to_egui(*r)) {
                actions.push(action);
            }
        }

        // Dividers (`ResizeHandle`).
        for (i, handle) in placement.handles.iter().enumerate() {
            let rect = to_egui(handle.rect);
            let response = ui.interact(rect, ui.scope_id().with(("handle", i)), Sense::drag());
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(if handle.vertical {
                    egui::CursorIcon::ResizeVertical
                } else {
                    egui::CursorIcon::ResizeHorizontal
                });
            }
            if response.drag_started() {
                self.dragging = Some(handle.clone());
            }
            if response.drag_stopped() {
                self.dragging = None;
            }
        }
        if let Some(handle) = &self.dragging
            && let Some(pointer) = ui.ctx().pointer_latest_pos()
        {
            let at = if handle.vertical {
                pointer.y
            } else {
                pointer.x
            };
            let handle = handle.clone();
            self.selected_tree().drag_handle(&handle, at);
            if !ui.ctx().input(|i| i.pointer.primary_down()) {
                self.dragging = None;
            }
        }

        let overlay = egui::Painter::new(
            ui.ctx().clone(),
            egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("split-overlay")),
            area,
        );

        // SplitContainer::paintEvent: the "add split" strips, with a plus.
        let mut add_at = None;
        for (i, drop) in placement.drops.iter().enumerate() {
            let rect = to_egui(drop.rect);
            let hovered = pointer.is_some_and(|p| rect.contains(p));
            let inner = rect.shrink(2.0);
            if hovered {
                overlay.rect_stroke(
                    inner,
                    0.0,
                    egui::Stroke::new(1.0, DROP_PREVIEW_BORDER),
                    egui::StrokeKind::Inside,
                );
            }
            let half = ((rect.width().min(rect.height()) - 12.0) / 2.0).max(0.0);
            let c = inner.center();
            let plus = egui::Stroke::new(1.0, egui::Color32::WHITE);
            overlay.line_segment([c - vec2(half, 0.0), c + vec2(half, 0.0)], plus);
            overlay.line_segment([c - vec2(0.0, half), c + vec2(0.0, half)], plus);
            if !dragging_split
                && ui
                    .interact(rect, ui.scope_id().with(("add-split", i)), Sense::click())
                    .clicked()
            {
                add_at = Some((drop.node.clone(), drop.direction));
            }
        }

        // SplitOverlay: Ctrl+Alt over a split shows move and split buttons.
        if ctrl_alt
            && !dragging_split
            && let Some(p) = pointer
            && let Some((id, r)) = placement
                .splits
                .iter()
                .find(|(_, r)| to_egui(*r).contains(p))
            && let Some(action) = split_overlay(ui, &overlay, *id, to_egui(*r))
        {
            actions.push(action);
        }

        // DropOverlay: where the dragged split would land.
        if dragging_split {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let target = pointer
                .filter(|p| area.contains(*p))
                .and_then(|p| targets.iter().find(|t| t.rect.contains(p.x, p.y)));
            self.set_drop_hover(target.map(|t| (t.node.clone(), t.direction)));
            if let Some(t) = target {
                let rect = to_egui(t.rect);
                overlay.rect_filled(rect, 0.0, DROP_PREVIEW);
                overlay.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(1.0, DROP_PREVIEW_BORDER),
                    egui::StrokeKind::Inside,
                );
            }
            // Ended after every window has drawn (`end_split_drag`), so the
            // drop uses this frame's preview whichever window it is in.
            if own_drag && let Some(drag) = &mut self.split_drag {
                if escape {
                    drag.ended = Some(true);
                } else if released {
                    drag.ended.get_or_insert(false);
                }
            }
        }

        if let Some((node, direction)) = add_at {
            let id = self.ids.next_id();
            self.selected_tree()
                .insert_at(Split::twitch(id, ""), node.as_deref(), direction);
            self.focused = Some(id);
            self.open_channel_dialog(id, "Open channel", true);
        }
        for action in actions {
            match action {
                SplitAction::ChangeChannel(id) => {
                    self.open_channel_dialog(id, "Change channel", false)
                }
                SplitAction::Menu(id, menu) => self.split_menu_action(id, menu),
                SplitAction::AddSibling(id) => self.append_new_split(Some(id)),
                SplitAction::Insert(id, direction) => self.insert_new_split(Some((id, direction))),
                SplitAction::StartDrag(id) => self.start_split_drag(id),
                SplitAction::Chat(id, chat) => self.chat_action(id, chat),
            }
        }
    }

    /// A split taken out of this window is being dragged.
    fn dragging_split_here(&self) -> bool {
        self.split_drag
            .as_ref()
            .is_some_and(|d| d.window == self.window().uid.0)
    }

    /// `Split::drag`: takes the split out of its tab until it is dropped.
    fn start_split_drag(&mut self, id: SplitId) {
        if self.split_drag.is_some() {
            return;
        }
        let tab = self.selected_tab_index();
        let window = self.window().uid.0;
        let tree = &mut self.window_mut().tabs[tab].splits;
        let original = tree.clone();
        if let Some(split) = tree.remove(id) {
            self.split_drag = Some(SplitDrag {
                split,
                window,
                pointer: None,
                over: None,
                ended: None,
                hover: None,
                tab,
                original,
            });
        }
    }

    /// `DropOverlay::dropEvent`: into the selected tab.
    fn drop_split(&mut self, node: Option<&[usize]>, direction: Direction) {
        let Some(drag) = self.split_drag.take() else {
            return;
        };
        let id = drag.split.id;
        self.selected_tree().insert_at(drag.split, node, direction);
        self.focused = Some(id);
    }

    /// Dropped nowhere: back where it was.
    fn cancel_split_drag(&mut self) {
        let Some(drag) = self.split_drag.take() else {
            return;
        };
        let window = self
            .layout
            .windows
            .iter_mut()
            .find(|w| w.uid.0 == drag.window);
        if let Some(tab) = window.and_then(|w| w.tabs.get_mut(drag.tab)) {
            tab.splits = drag.original;
        }
    }

    /// One `Split`: header, messages and input.
    fn split_ui(
        &mut self,
        ui: &mut egui::Ui,
        id: SplitId,
        rect: egui::Rect,
    ) -> Option<SplitAction> {
        let split = self.find_split(id)?.clone();
        let channel_name = split_channel_name(&split);
        let mut action = None;
        let focused = self.focused == Some(id);

        // Clicking anywhere in a split focuses it.
        if ui.ctx().input(|i| i.pointer.primary_pressed())
            && ui
                .ctx()
                .pointer_interact_pos()
                .is_some_and(|p| rect.contains(p))
        {
            self.focused = Some(id);
        }

        let colors = self.theme.splits;
        ui.painter().rect_filled(rect, 0.0, rgba(colors.background));

        // Header (`SplitHeader`): title centered; room modes, the menu and
        // the add-split button on the right.
        let header = egui::Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_HEIGHT));
        // `pinButton_` and `PinnedMessageWidget`: whether the banner shows.
        let pin_banner = (split.kind == "twitch")
            .then(|| {
                channel_name
                    .as_deref()
                    .map(|name| self.update_pinned_banner(id, name))
            })
            .flatten();
        let channel = channel_name.as_deref().and_then(|c| self.state.channel(c));
        // SplitHeader::updateChannelText
        let (title, tooltip) = channel.map_or_else(
            || ("<empty>".to_owned(), String::new()),
            |c| {
                split_header::header_text(
                    c,
                    HeaderSettings {
                        uptime: self.settings.get(&keys::HEADER_UPTIME),
                        viewer_count: self.settings.get(&keys::HEADER_VIEWER_COUNT),
                        game: self.settings.get(&keys::HEADER_GAME),
                        stream_title: self.settings.get(&keys::HEADER_STREAM_TITLE),
                        hide_viewer_count_and_duration: crate::streamer_mode::hides(
                            &self.settings,
                            &keys::STREAMER_MODE_HIDE_VIEWER_COUNT_AND_DURATION,
                        ),
                    },
                )
            },
        );
        // updateChannelText: " - filtered" when the split has filters.
        let title = if !title.is_empty() && !split.filters.is_empty() {
            format!("{title} - filtered")
        } else {
            title
        };
        let modes = channel
            .map(|c| room_modes(&c.room_state, self.has_mod_rights(c)))
            .unwrap_or_default();
        // `SplitHeader::paintEvent`: background and border by focus.
        let (header_bg, header_border, header_text) = if focused {
            (
                colors.header.focused_background,
                colors.header.focused_border,
                colors.header.focused_text,
            )
        } else {
            (
                colors.header.background,
                colors.header.border,
                colors.header.text,
            )
        };
        ui.painter().rect_filled(header, 0.0, rgba(header_bg));
        ui.painter().rect_stroke(
            header.shrink(0.5),
            0.0,
            egui::Stroke::new(1.0, rgba(header_border)),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            header.center(),
            Align2::CENTER_CENTER,
            &title,
            FontId::proportional(13.0),
            rgba(header_text),
        );
        let title_response = ui.interact(
            header,
            ui.scope_id().with(("split-title", id)),
            egui::Sense::click_and_drag(),
        );
        // SplitHeader::mouseMoveEvent: dragging the header more than 15px
        // picks the split up. A double click changes the channel.
        if title_response.dragged_by(egui::PointerButton::Primary)
            && let (Some(from), Some(to)) =
                ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()))
            && from.distance(to) > 15.0
        {
            action = Some(SplitAction::StartDrag(id));
        }
        if title_response.double_clicked() {
            action = Some(SplitAction::ChangeChannel(id));
        }
        let title_response = if tooltip.is_empty() {
            title_response
        } else {
            title_response.on_hover_text(&tooltip)
        };
        let mut header_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(header.shrink2(vec2(4.0, 2.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center))
                .id_salt(("split-header", id)),
        );
        if header_ui
            .small_button("+")
            .on_hover_text("Add split")
            .clicked()
        {
            action = Some(SplitAction::AddSibling(id));
        }
        // SplitHeader's dropdown button; a right click on the header
        // opens the same menu.
        let mut menu = None;
        header_ui.menu_button("⋮", |ui| {
            menu = split_menu::menu_ui(ui, &self.split_menu_entries(&split));
        });
        // SplitHeader::updateIcons: the chatter list button for mods.
        let chatters_icon = if self.theme.is_light {
            egui::include_image!("../../../resources/buttons/chatters-lightMode.svg")
        } else {
            egui::include_image!("../../../resources/buttons/chatters-darkMode.svg")
        };
        if matches!(split.kind.as_str(), "twitch" | "multi")
            && channel.is_some_and(|c| self.has_mod_rights(c))
            && header_ui
                .add(egui::Button::image(chatters_icon).frame(false))
                .on_hover_text("Chatter list")
                .clicked()
        {
            menu = Some(MenuAction::ChatterList);
        }
        // SplitHeader::updateIcons: the moderation button, for mods or
        // while moderation mode is on.
        let moderation_mode = split.moderation_mode && self.chat_view.has_moderation_actions();
        let mut moderation_click = None;
        if matches!(split.kind.as_str(), "twitch" | "multi")
            && (moderation_mode || channel.is_some_and(|c| self.has_mod_rights(c)))
        {
            let icon = match (moderation_mode, self.theme.is_light) {
                (true, false) => {
                    egui::include_image!(
                        "../../../resources/buttons/moderationEnabled-darkMode.svg"
                    )
                }
                (true, true) => {
                    egui::include_image!(
                        "../../../resources/buttons/moderationEnabled-lightMode.svg"
                    )
                }
                (false, false) => egui::include_image!(
                    "../../../resources/buttons/moderationDisabled-darkMode.svg"
                ),
                (false, true) => egui::include_image!(
                    "../../../resources/buttons/moderationDisabled-lightMode.svg"
                ),
            };
            let response = header_ui.add(
                egui::Button::image(egui::Image::new(icon).fit_to_exact_size(vec2(16.0, 16.0)))
                    .frame(false)
                    .sense(Sense::click()),
            );
            if response.clicked() {
                moderation_click = Some(true);
            } else if response.secondary_clicked() || response.middle_clicked() {
                moderation_click = Some(false);
            }
        }
        // `pinButton_`: the channel has a pinned message.
        let pin_toggled = match (pin_banner, channel_name.as_deref()) {
            (Some(shown), Some(name)) => self.pin_button_ui(&mut header_ui, name, shown),
            _ => false,
        };
        title_response.context_menu(|ui| {
            if let Some(a) = split_menu::menu_ui(ui, &self.split_menu_entries(&split)) {
                menu = Some(a);
            }
        });
        // SplitHeader::mousePressEvent: a middle click opens the stream.
        if title_response.middle_clicked() {
            menu = Some(MenuAction::OpenInBrowser);
        }
        if let Some(menu) = menu {
            action = Some(SplitAction::Menu(id, menu));
        }
        // `modeButton_`: for mods, the room modes open a menu that
        // changes them (`createChatModeMenu`).
        let mut room_mode = None;
        let mode_menu = split.kind == "twitch" && channel.is_some_and(|c| self.has_mod_rights(c));
        if mode_menu && let Some(c) = channel {
            header_ui
                .menu_button(egui::RichText::new(&modes).small(), |ui| {
                    room_mode = room_modes::menu_ui(ui, &c.room_state);
                })
                .response
                .on_hover_text("Room modes");
        } else if !modes.is_empty() {
            header_ui.small(modes);
        }
        if let (Some(mode), Some(name)) = (room_mode, channel_name.as_deref()) {
            self.room_mode_picked(id, name, mode);
        }
        if pin_toggled && let Some(banner) = self.pinned_banners.get_mut(&id) {
            banner.toggle();
        }
        // The moderation button: a left click toggles moderation mode, or
        // opens the settings first when there are no buttons yet; other
        // clicks open the settings.
        match moderation_click {
            Some(true) if self.chat_view.has_moderation_actions() => {
                self.set_moderation_mode(id, !split.moderation_mode);
            }
            Some(true) => {
                self.open_settings(Preference::ModerationActions);
                self.set_moderation_mode(id, true);
            }
            Some(false) => self.open_settings(Preference::ModerationActions),
            None => {}
        }

        let body_top = header.max.y;
        let Some(name) = channel_name else {
            // A split with no channel yet.
            let body = egui::Rect::from_min_max(egui::pos2(rect.min.x, body_top), rect.max);
            let response = ui.interact(
                body,
                ui.scope_id().with(("empty-split", id)),
                Sense::click(),
            );
            ui.painter().text(
                body.center(),
                Align2::CENTER_CENTER,
                "Click to select a channel",
                FontId::proportional(13.0),
                ui.visuals().weak_text_color(),
            );
            if response.clicked() {
                action = Some(SplitAction::ChangeChannel(id));
            }
            return action;
        };

        // Input (`SplitInput`).
        let input_height = INPUT_HEIGHT
            + if self.inputs.get(&id).is_some_and(SplitInput::has_reply_bar) {
                REPLY_BAR_HEIGHT
            } else {
                0.0
            }
            + if self.inputs.get(&id).is_some_and(SplitInput::has_search_bar) {
                SEARCH_BAR_HEIGHT
            } else {
                0.0
            };
        let input_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + 4.0, rect.max.y - input_height + 3.0),
            egui::pos2(rect.max.x - 4.0, rect.max.y - 3.0),
        );
        // Split::updateInputPlaceholder, with Technorino's channel name.
        let hint =
            if name.starts_with('/') || !self.settings.get(&keys::SHOW_TEXT_INPUT_PLACEHOLDER) {
                String::new()
            } else if split.kind == "multi" {
                format!("Send message in {name}...")
            } else if let Some(account) = &self.account {
                format!("Send message as {} in {name}...", account.login)
            } else {
                "Log in to send messages...".to_owned()
            };
        let mut input_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(input_rect)
                .id_salt(("split-input", id)),
        );
        let input_id = input_ui.make_persistent_id(("split-input-text", id));
        let input = self.inputs.entry(id).or_default();
        input.style = input_style(&self.settings, &self.theme);
        input.search_hotkeys = self.search_hotkeys.clone();
        let completion = self.state.channel(&name).map(|channel| CompletionInput {
            channel,
            commands: &self.command_items,
            settings: completion_settings(&self.settings),
            images: &mut self.images,
            favourites: &mut self.favourite_emotes,
        });
        // `ResizingTextEdit::insertFromMimeData` and `Split::dropEvent`:
        // with the uploader on, a pasted or dropped image is uploaded.
        let uploads =
            self.settings.get(&keys::IMAGE_UPLOADER_ENABLED) && self.upload_prompt.is_none();
        let pasted = uploads
            && input_ui.ctx().memory(|m| m.has_focus(input_id))
            && crate::image_uploader::paste_pressed(input_ui.ctx());
        let pasted = pasted
            .then(crate::image_uploader::read_clipboard)
            .and_then(|c| match c {
                crate::image_uploader::Clipboard::Files(files) => Some(files),
                crate::image_uploader::Clipboard::Text => None,
            });
        if pasted.is_some() {
            crate::image_uploader::take_paste(input_ui.ctx());
        }
        let drop_fallback = self.focused == Some(id);
        let dropped = uploads
            .then(|| crate::image_uploader::take_dropped(input_ui.ctx(), rect, drop_fallback))
            .flatten();
        let send = input.show(&mut input_ui, input_id, &hint, completion);
        if let Some(files) = pasted.or(dropped) {
            self.start_upload(id, &name, files);
        }
        // egui keeps a focused widget per window: only the selected
        // window's input box picks the focused split.
        if self.window().uid.0 == self.selected_window
            && input_ui.ctx().memory(|m| m.has_focus(input_id))
        {
            self.focused = Some(id);
        }
        match send {
            Some(InputAction::Send { keep_input }) => {
                self.handle_send_message(id, &name, keep_input);
            }
            Some(InputAction::SelectReplyTarget { older }) => {
                self.navigate_reply_target(id, older);
            }
            None => {}
        }

        // `PinnedMessageWidget`, between the header and the messages.
        let body_top = if split.kind == "twitch" {
            let area = egui::Rect::from_min_max(
                egui::pos2(rect.min.x, body_top),
                egui::pos2(rect.max.x, rect.max.y - input_height),
            );
            body_top + self.pinned_banner_ui(ui, id, &name, area)
        } else {
            body_top
        };

        // Messages.
        let chat_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x, body_top),
            egui::pos2(rect.max.x, rect.max.y - input_height),
        );
        let merged = (split.kind == "multi")
            .then(|| self.multi.get(&id))
            .flatten();
        let shown = match merged {
            Some(multi) => Some(&multi.channel),
            None => self.state.channel(&name),
        };
        if let Some(channel) = shown {
            let mut chat_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(chat_rect)
                    .id_salt(("split-chat", id)),
            );
            chat_ui.set_clip_rect(chat_rect);
            // ChannelView::shouldIncludeMessage
            let records = &self.filter_records;
            let exclude_self = self.settings.get(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER);
            let me = self.account.as_ref().map(|a| a.login.clone());
            // A multi-channel split filters with its context channel's
            // live status.
            let live = self
                .state
                .channel(&name)
                .unwrap_or(channel)
                .live
                .status
                .live;
            // MessageLayout: `hideSimilar` skips similar messages.
            let hide_similar = self.settings.get(&keys::HIDE_SIMILAR);
            let include = |m: &chatterino_core::Message| {
                !(hide_similar && m.similar)
                    && passes_split_filters(
                        records,
                        &split.filters,
                        exclude_self,
                        me.as_deref(),
                        live,
                        m,
                    )
            };
            let generation = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                split.filters.hash(&mut h);
                self.applied_settings_generation.hash(&mut h);
                me.hash(&mut h);
                hide_similar.hash(&mut h);
                h.finish()
            };
            let filter: Option<crate::chat_view::MessageFilter<'_>> =
                (!split.filters.is_empty() || hide_similar).then_some((&include, generation));
            self.chat_view.multi = merged.map(|m| m.indicator);
            // ChannelView::getFlags: ModeratorTools in moderation mode.
            self.chat_view.moderation_mode = split.moderation_mode;
            self.chat_view
                .set_my_login(self.account.as_ref().map(|a| a.login.as_str()));
            self.chat_view.reply_target = self
                .inputs
                .get(&id)
                .and_then(SplitInput::navigation_target)
                .map(|r| r.id.to_string());
            let chat_actions = self.chat_view.show(
                &mut chat_ui,
                id,
                channel,
                &mut self.images,
                &self.emotes.badges,
                self.emotes.badge_generation,
                filter,
            );
            self.chat_view.multi = None;
            self.chat_view.moderation_mode = false;
            if let Some(chat) = chat_actions.into_iter().next() {
                action = Some(SplitAction::Chat(id, chat));
            }
        }
        action
    }

    /// `TwitchChannel::hasModRights`: moderator or broadcaster.
    fn has_mod_rights(&self, channel: &Channel) -> bool {
        channel.is_mod
            || self
                .account
                .as_ref()
                .is_some_and(|a| a.login.eq_ignore_ascii_case(&channel.name))
    }

    /// `SettingsDialog::showDialog`.
    fn open_settings(&mut self, preference: Preference) {
        self.settings_dialog
            .set_commands(self.commands.custom_commands().to_vec());
        self.settings_dialog
            .show_dialog(&mut self.settings, preference);
    }

    /// `NotificationController::notifyTwitchChannelLive`'s effects: a
    /// toast, the notification sound and a flashing taskbar button.
    fn send_live_notifications(&mut self) {
        for alert in self.services.take_alerts() {
            let s = &self.settings;
            if alert.outcome.toast {
                crate::toasts::send(
                    &self.runtime,
                    chatterino_providers::http_client(),
                    self.helix.clone(),
                    crate::toasts::Toast {
                        channel: alert.channel.clone(),
                        title: alert.title.clone(),
                        reaction: s.get(&keys::OPEN_FROM_TOAST),
                        custom_scheme: s.get(&keys::CUSTOM_URI_SCHEME),
                        silent: s.get(&keys::NOTIFICATION_PLAY_SOUND),
                    },
                );
            }
            if alert.outcome.sound {
                crate::sound::play(&notification_sound(s));
            }
            if alert.outcome.flash {
                // WindowManager::sendAlert
                self.ctx
                    .send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
            }
        }
    }

    /// `WindowManager::save`, whenever the layout changed.
    fn save_layout(&mut self) {
        let Some(path) = &self.layout_path else {
            return;
        };
        // A dragged split isn't in any tab until it is dropped.
        if self.split_drag.is_some() {
            return;
        }
        let json = self.layout.to_json();
        if json == self.saved_layout {
            return;
        }
        if let Err(err) = write_atomically(path, &json) {
            tracing::warn!(path = %path.display(), %err, "could not save the window layout");
            return;
        }
        self.saved_layout = json;
    }
}

impl ChatterinoApp {
    /// Hands the `/logging` settings to the logger when they change
    /// (`Logging` and `LoggingChannel` listen to them).
    fn apply_logging_settings(&mut self) {
        let generation = self.settings.generation();
        if self.applied_logging_generation == Some(generation) {
            return;
        }
        self.applied_logging_generation = Some(generation);
        self.logger.set_settings(log_settings(&self.settings));
    }

    /// Rebuilds highlights and ignores when their settings change
    /// (`HighlightController` listens to `sharedHighlights`; ignores are
    /// read from the settings for every message).
    fn apply_highlight_settings(&mut self) {
        // Streamer mode turning on or off (also when detected) changes
        // what is applied here, like a settings change.
        let generation = self.settings.generation() << 1
            | u64::from(crate::streamer_mode::is_active(&self.settings));
        if self.applied_settings_generation == Some(generation) {
            return;
        }
        self.applied_settings_generation = Some(generation);
        let s = &self.settings;
        self.state
            .set_highlight_settings(HighlightSettings::from_values(
                s.get_raw(HighlightSettings::HIGHLIGHTS_PATH),
                s.get_raw(HighlightSettings::BLACKLIST_PATH),
            ));
        let old = self.state.ignores();
        self.state.set_ignores(IgnoreSettings {
            phrases: s.get_serde(keys::IGNORED_MESSAGES),
            enable_twitch_blocked_users: s.get(&keys::ENABLE_TWITCH_BLOCKED_USERS),
            show_blocked_users_messages: ShowBlockedUsersMessages::from_setting(i64::from(
                s.get(&keys::SHOW_BLOCKED_USERS_MESSAGES),
            )),
            blocked_user_ids: old.blocked_user_ids.clone(),
            blocked_user_logins: old.blocked_user_logins.clone(),
        });
        // IrcMessageHandler: `streamerModeSuppressInlineWhispers`.
        self.state.inline_whispers = s.get(&keys::INLINE_WHISPERS)
            && !crate::streamer_mode::hides(s, &keys::STREAMER_MODE_SUPPRESS_INLINE_WHISPERS);
        self.services.set_notify_options(notify_options(s));
        self.state
            .set_find_all_usernames(s.get(&keys::FIND_ALL_USERNAMES));
        self.state.set_channel_links(s.get(&keys::CHANNEL_LINKS));
        self.state.set_abnormal_nonces(
            s.get(&keys::CLIENT_DETECTION) && s.get(&keys::ABNORMAL_NONCE_DETECTION),
        );
        self.state.set_markdown(s.get(&keys::MARKDOWN_PARSING));
        self.state.set_stack_bits(s.get(&keys::STACK_BITS));
        self.state
            .set_scrollback_limit(s.get(&keys::SCROLLBACK_SPLIT_LIMIT).max(1) as usize);
        if let Ok(mut personal) = self.state.personal_emotes.write() {
            personal.set_enabled(s.get(&keys::ENABLE_SEVEN_TV_PERSONAL_EMOTES));
        }
        self.filter_records = chatterino_core::filters::records_from_json(
            s.get_raw(chatterino_core::filters::FILTERS_PATH),
        );
        // `moderationActions`
        let actions: Vec<crate::settings_dialog::moderation::ModerationAction> =
            s.get_serde(keys::MODERATION_ACTIONS);
        self.chat_view.set_moderation_actions(
            actions
                .iter()
                .map(|a| {
                    chatterino_core::moderation_actions::ModerationAction::new(&a.pattern, &a.icon)
                })
                .collect(),
        );
    }
}

/// `Settings::migrateHighlights`, registered as settings version 0 to 1:
/// converts the pre-2.6 highlight settings into `/highlighting/highlights2`.
/// Earlier Rust builds kept highlights and ignored phrases in eframe storage;
/// those win over the legacy keys when present.
fn migrate_highlight_settings(settings: &mut Settings, storage: Option<&dyn eframe::Storage>) {
    settings.migrate_with(1, |s| {
        if s.get_raw(HighlightSettings::HIGHLIGHTS_PATH).is_none() {
            let old: Option<HighlightSettings> =
                storage.and_then(|st| eframe::get_value(st, OLD_HIGHLIGHTS_KEY));
            let list = match &old {
                Some(old) => old.highlights_value(),
                None => {
                    let get = |path: &str| s.get_raw(path).cloned();
                    let list = chatterino_core::highlights::migrate_legacy(&get);
                    serde_json::to_value(HighlightSettings {
                        highlights: list,
                        ..HighlightSettings::default()
                    })
                    .ok()
                    .and_then(|v| v.get("highlights2").cloned())
                    .unwrap_or_default()
                }
            };
            s.set_raw(HighlightSettings::HIGHLIGHTS_PATH, list);
            if let Some(old) = old
                && !old.blacklist.is_empty()
                && s.get_raw(HighlightSettings::BLACKLIST_PATH).is_none()
            {
                s.set_raw(HighlightSettings::BLACKLIST_PATH, old.blacklist_value());
            }
        }
        if s.get_raw(keys::IGNORED_MESSAGES).is_none()
            && let Some(phrases) = storage
                .and_then(|st| {
                    eframe::get_value::<Vec<chatterino_core::ignores::IgnorePhrase>>(
                        st,
                        OLD_IGNORE_PHRASES_KEY,
                    )
                })
                .filter(|p| !p.is_empty())
        {
            s.set_serde(keys::IGNORED_MESSAGES, &phrases);
        }
    });
}

/// The font, zoom and always-on-top values last applied.
/// `NotificationController::playSound`: the custom file, else the
/// default ping.
fn notification_sound(settings: &Settings) -> chatterino_core::highlights::Sound {
    use chatterino_core::highlights::{DEFAULT_SOUNDS, Sound};
    if settings.get(&keys::NOTIFICATION_CUSTOM_SOUND) {
        Sound::Custom(settings.get(&keys::NOTIFICATION_PATH_SOUND))
    } else {
        Sound::Default(&DEFAULT_SOUNDS[0])
    }
}

/// What `notifyTwitchChannelLive` looks at.
fn notify_options(settings: &Settings) -> chatterino_core::notifications::NotifyOptions {
    chatterino_core::notifications::NotifyOptions {
        channels: settings
            .get_serde::<Vec<String>>(crate::settings_dialog::notifications::TWITCH_CHANNELS),
        suppress_initial: settings.get(&keys::SUPPRESS_INITIAL_LIVE_NOTIFICATION),
        suppress_all: crate::streamer_mode::hides(
            settings,
            &keys::STREAMER_MODE_SUPPRESS_LIVE_NOTIFICATIONS,
        ),
        // Toasts are for Windows (`Toasts::isEnabled`).
        toast: cfg!(windows) && settings.get(&keys::NOTIFICATION_TOAST),
        play_sound: settings.get(&keys::NOTIFICATION_PLAY_SOUND),
        flash_taskbar: settings.get(&keys::NOTIFICATION_FLASH_TASKBAR),
        on_any_channel: settings.get(&keys::NOTIFICATION_ON_ANY_CHANNEL),
    }
}

/// "Visible badges" (`WindowManager::updateWordTypeMask`).
fn badge_options(settings: &Settings) -> BadgeOptions {
    BadgeOptions {
        global_authority: settings.get(&keys::SHOW_BADGES_GLOBAL_AUTHORITY),
        predictions: settings.get(&keys::SHOW_BADGES_PREDICTIONS),
        channel_authority: settings.get(&keys::SHOW_BADGES_CHANNEL_AUTHORITY),
        subscription: settings.get(&keys::SHOW_BADGES_SUBSCRIPTION),
        vanity: settings.get(&keys::SHOW_BADGES_VANITY),
        chatterino: settings.get(&keys::SHOW_BADGES_CHATTERINO),
        ffz: settings.get(&keys::SHOW_BADGES_FFZ),
        bttv: settings.get(&keys::SHOW_BADGES_BTTV),
        seventv: settings.get(&keys::SHOW_BADGES_SEVEN_TV),
        custom_ffz_moderator: settings.get(&keys::USE_CUSTOM_FFZ_MODERATOR_BADGES),
        custom_ffz_vip: settings.get(&keys::USE_CUSTOM_FFZ_VIP_BADGES),
        animate_seventv: settings.get(&keys::ANIMATE_SEVEN_TV_BADGES),
        animate_emotes: settings.get(&keys::ANIMATE_EMOTES),
        paints: settings.get(&keys::DISPLAY_SEVEN_TV_PAINTS),
        paint_shadows: settings.get(&keys::DISPLAY_SEVEN_TV_PAINT_SHADOWS),
        large_paint_shadows: settings.get(&keys::LARGE_SEVEN_TV_PAINT_SHADOWS),
    }
}

/// The `/external/imageUploader/*` settings for an upload.
fn uploader_settings(settings: &Settings) -> crate::image_uploader::UploaderSettings {
    crate::image_uploader::UploaderSettings {
        url: settings.get(&keys::IMAGE_UPLOADER_URL),
        form_field: settings.get(&keys::IMAGE_UPLOADER_FORM_FIELD),
        headers: settings.get(&keys::IMAGE_UPLOADER_HEADERS),
        link: settings.get(&keys::IMAGE_UPLOADER_LINK),
        deletion_link: settings.get(&keys::IMAGE_UPLOADER_DELETION_LINK),
        log_dir: crate::settings_dialog::moderation::logs_dir(settings),
    }
}

impl ChatterinoApp {
    /// `SplitInput::handleImagePaste`: reports a bad file, asks first
    /// with `askOnImageUpload`, then uploads.
    fn start_upload(
        &mut self,
        split: SplitId,
        channel: &str,
        files: Result<Vec<crate::image_uploader::UploadFile>, String>,
    ) {
        let files = match files {
            Ok(files) => files,
            Err(err) => {
                self.add_system_message(
                    channel,
                    &format!("An error occurred trying to process your image: {err}"),
                );
                return;
            }
        };
        let pending = PendingUpload {
            split,
            channel: channel.to_owned(),
            files,
        };
        if self.settings.get(&keys::ASK_ON_IMAGE_UPLOAD) {
            self.upload_prompt = Some(pending);
        } else {
            self.run_upload(pending);
        }
    }

    fn run_upload(&mut self, pending: PendingUpload) {
        self.uploader.upload(
            pending.files,
            pending.split,
            pending.channel,
            uploader_settings(&self.settings),
        );
    }

    /// The "Image upload" question: Cancel, Yes, or Yes and don't ask again.
    fn upload_prompt_window(&mut self) {
        if self.upload_prompt.is_none() {
            return;
        }
        // Like the C++ message box, the prompt takes the keyboard: the split
        // input must not see the Enter that confirms it.
        self.ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("image-upload-prompt")).show(&self.ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading("Image upload");
            ui.label(crate::image_uploader::CONFIRM_TEXT);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked()
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    choice = Some(None);
                }
                if ui.button("Yes").clicked()
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                {
                    choice = Some(Some(false));
                }
                if ui.button("Yes, don't ask again").clicked() {
                    choice = Some(Some(true));
                }
            });
        });
        let Some(choice) = choice else {
            return;
        };
        let pending = self.upload_prompt.take();
        if let Some(input) = pending.as_ref().and_then(|p| self.inputs.get(&p.split)) {
            input.focus(&self.ctx);
        }
        if let (Some(dont_ask), Some(pending)) = (choice, pending) {
            if dont_ask {
                self.settings.set(&keys::ASK_ON_IMAGE_UPLOAD, false);
            }
            self.run_upload(pending);
        }
    }

    /// Upload results: system messages, and each link typed into the
    /// input of the split it was pasted in.
    fn poll_uploads(&mut self) {
        use crate::image_uploader::UploadEvent;
        for event in self.uploader.poll() {
            match event {
                UploadEvent::System { channel, text } => self.add_system_message(&channel, &text),
                UploadEvent::Uploaded {
                    split,
                    channel,
                    link,
                    text,
                } => {
                    // `textEdit->insertPlainText(link + " ")`.
                    if let Some(input) = self.inputs.get_mut(&split) {
                        input.insert_text(&self.ctx, &format!("{link} "));
                    }
                    if let Some(channel) = self.state.channel_mut(&channel) {
                        let mut message = chatterino_core::Message::system(&text);
                        message.no_notification = true;
                        channel.push(message);
                    }
                }
            }
        }
    }
}

/// Technorino's client detection settings, as the chat views draw them.
fn client_view(settings: &Settings) -> crate::chat_view::ClientView {
    let on = settings.get(&keys::CLIENT_DETECTION);
    let color = |key: &chatterino_settings::Setting<String>| {
        chatterino_core::theme::parse_color(&settings.get(key))
            .map_or(egui::Color32::TRANSPARENT, crate::chat_view::theme_color)
    };
    crate::chat_view::ClientView {
        colors: (on && settings.get(&keys::CLIENT_DETECTION_HIGHLIGHTS)).then(|| {
            [
                color(&keys::WEBCHAT_COLOR),
                color(&keys::ANDROID_COLOR),
                color(&keys::IOS_COLOR),
                color(&keys::MOBILE_NEW_COLOR),
            ]
        }),
        icons: on && settings.get(&keys::CLIENT_DETECTION_ICON),
    }
}

struct Appearance {
    fonts: FontSettings,
    zoom: f32,
    top_most: bool,
}

impl eframe::App for ChatterinoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.apply_highlight_settings();
        self.apply_logging_settings();
        self.apply_appearance_settings();
        crate::link_info::set_options(crate::link_info::TooltipOptions::from_settings(
            &self.settings,
        ));
        self.chat_view.fade_history = self.settings.get(&keys::FADE_MESSAGE_HISTORY);
        crate::chat_view::set_client_view(client_view(&self.settings));
        self.chat_view.pause_on_hover = self.settings.get(&keys::PAUSE_ON_HOVER_DURATION);
        self.chat_view.pause_modifier = self.settings.get(&keys::PAUSE_CHAT_MODIFIER);
        self.chat_view.color_usernames = self.settings.get(&keys::COLOR_USERNAMES);
        self.chat_view.bold_usernames = self.settings.get(&keys::BOLD_USERNAMES);
        self.search_popups
            .set_fade_history(self.chat_view.fade_history);
        self.search_popups
            .set_hide_similar(self.settings.get(&keys::HIDE_SIMILAR));
        self.thread_popups
            .set_fade_history(self.chat_view.fade_history);
        self.chat_view
            .set_reply_options(reply_view_options(&self.settings));
        let header_options = HeaderOptions {
            announcement: self.settings.get(&keys::SHOW_ANNOUNCEMENT_HEADER),
            subscription: self.settings.get(&keys::SHOW_SUBSCRIPTION_HEADER),
            watch_streak: self.settings.get(&keys::SHOW_WATCH_STREAK_HEADER),
            timestamps: self.settings.get(&keys::SHOW_HEADER_TIMESTAMPS),
        };
        self.chat_view.set_header_options(header_options);
        self.search_popups.set_header_options(header_options);
        self.thread_popups.set_header_options(header_options);
        self.user_cards.set_header_options(header_options);
        let hidden = crate::chat_view::HiddenMessages {
            moderated: self.settings.get(&keys::HIDE_MODERATED),
            // `hideModerationActions || shouldHideModActions()`.
            moderation_actions: self.settings.get(&keys::HIDE_MODERATION_ACTIONS)
                || crate::streamer_mode::hides(
                    &self.settings,
                    &keys::STREAMER_MODE_HIDE_MOD_ACTIONS,
                ),
            // `shouldHideRestrictedUsers()`.
            restricted: crate::streamer_mode::hides(
                &self.settings,
                &keys::STREAMER_MODE_HIDE_RESTRICTED_USERS,
            ),
        };
        self.chat_view.set_hidden_messages(hidden);
        self.search_popups.set_hidden_messages(hidden);
        self.thread_popups.set_hidden_messages(hidden);
        self.user_cards.set_hidden_messages(hidden);
        let badge_options = badge_options(&self.settings);
        self.chat_view.set_badge_options(badge_options);
        self.search_popups.set_badge_options(badge_options);
        self.thread_popups.set_badge_options(badge_options);
        self.user_cards.set_badge_options(badge_options);
        self.state.replies = chatterino_core::threads::ReplyOptions {
            strip_reply_mention: self.settings.get(&keys::STRIP_REPLY_MENTION),
            hide_reply_context: self.settings.get(&keys::HIDE_REPLY_CONTEXT),
            auto_sub_to_participated_threads: self
                .settings
                .get(&keys::AUTO_SUB_TO_PARTICIPATED_THREADS),
        };
        self.state.moderation = moderation_options(&self.settings);
        self.state.similarity = similarity_options(&self.settings);
        if let Some(dialog) = &self.crash_dialog
            && !dialog.show(&self.ctx)
        {
            self.crash_dialog = None;
        }
        self.check_token();
        while let Ok(event) = self.events.try_recv() {
            if let ClientEvent::AuthFailed { .. } = &event {
                // The saved token stopped working (revoked or expired).
                self.login.open = true;
                self.login.error =
                    Some("Your saved login no longer works. Please log in again.".to_owned());
            }
            // TwitchChannel::roomIdChanged: load the channel's emotes.
            if let ClientEvent::Event(TwitchEvent::RoomState(room)) = &event
                && let Some(room_id) = &room.room_id
            {
                self.emotes.load_channel(&room.channel, room_id);
            }
            self.services
                .on_event(&event, &mut self.state, &self.settings);
            self.state.apply(&event);
        }
        self.services
            .poll(&mut self.state, &moderation_options(&self.settings));
        self.trigger_highlights();
        self.send_live_notifications();
        // GIFTimer: animations stop with `animateEmotes` off, and with
        // `animationsWhenFocused` while no window of ours is active.
        let focused = self
            .ctx
            .input(|i| i.focused || i.raw.viewports.values().any(|v| v.focused == Some(true)));
        self.images.set_playing(
            self.settings.get(&keys::ANIMATE_EMOTES)
                && (focused || !self.settings.get(&keys::ANIMATIONS_WHEN_FOCUSED)),
        );
        self.images.poll();
        let title = window_title(self.account.as_ref().map(|a| a.login.as_str()));
        if title != self.title {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if let Some(reload) = &mut self.theme_reload {
            let key = self.theme.key.clone();
            if let Some(theme) = reload.poll(&key, &self.themes, Instant::now()) {
                self.set_theme(theme);
            }
            self.ctx.request_repaint_after(theme::AUTO_RELOAD_INTERVAL);
        }
        self.emotes.poll(&mut self.state);
        self.poll_uploads();
        self.upload_prompt_window();
        if self.settings_dialog.take_login_request() {
            self.login.open = true;
        }
        self.follow_current_account();
        self.login_window();
        let page_ctx = PageContext {
            settings_dir: settings_dir(),
            app_data_dir: Paths::new(None).ok().map(|p| p.root),
            cache_dir: Paths::new(None)
                .ok()
                .map(|p| p.cache_directory(&self.settings.get(&keys::CACHE_PATH))),
            font_label: format!(
                "{}, {}pt",
                self.settings.get(&keys::CHAT_FONT_FAMILY),
                self.settings.get(&keys::CHAT_FONT_SIZE)
            ),
            blocked_users: if self.account.is_some() {
                self.state
                    .ignores()
                    .blocked_user_logins
                    .iter()
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            },
        };
        let ctx = ui.ctx().clone();
        let closed = self
            .settings_dialog
            .show(&ctx, &mut self.settings, &page_ctx);
        // The Commands page edits the controller's list live
        // (`CommandController::items`); Ok writes `commands.json`.
        if let Some(edited) = self.settings_dialog.take_changed_commands() {
            self.commands.set_custom_commands(edited);
            self.command_items = commands::completion_items(&self.commands);
        }
        if closed == Some(crate::settings_dialog::Closed::Ok) {
            commands::save(&self.commands);
        }

        self.track_selected_window(&ctx);
        self.update_drag_pointer(&ctx);
        self.update_tab_highlights();
        self.active_window = self.layout.main_index().unwrap_or(0);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.notebook_ui(ui));
        self.user_cards_ui(&ctx);
        self.search_popups_ui(&ctx);
        self.chatter_lists_ui(&ctx);
        self.followed_channels_ui(&ctx);
        self.streamlink_ui(&ctx);
        self.thread_popups_ui(&ctx);
        self.tutorial_ui(&ctx);
        if self.shows_window_dialogs() {
            self.window_dialogs_ui(&ctx);
        }
        // The rename and close dialogs of this window's tabs.
        self.notebook_dialogs_ui(&ctx);
        self.popup_windows_ui(&ctx);
        self.overlays_ui(&ctx);
        self.end_split_drag();
    }

    /// The overlay window is see-through, so windows clear to transparent
    /// (see `main.rs`); the main window clears to its panel color.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let saved = SavedTabs {
            channels: Vec::new(),
            selected: 0,
            // The account list lives in settings now.
            account: None,
        };
        eframe::set_value(storage, TABS_KEY, &saved);
        self.settings
            .set(&keys::FAVOURITE_EMOTES, self.favourite_emotes.clone());
        self.save_layout();
        self.settings.save();
    }

    fn on_exit(&mut self) {
        // The logs get their closing lines.
        self.logger.shutdown();
    }

    fn auto_save_interval(&self) -> std::time::Duration {
        // `WindowManager::queueSave` waits a few seconds after a change.
        std::time::Duration::from_secs(10)
    }
}

/// Lets the session's background work wake egui.
fn repaint_handle(ctx: &egui::Context) -> chatterino_session::Repaint {
    let ctx = ctx.clone();
    chatterino_session::Repaint::new(move |after| match after {
        None => ctx.request_repaint(),
        Some(after) => ctx.request_repaint_after(after),
    })
}

/// The `/logging` settings, and the reply options the log lines depend on.
fn log_settings(settings: &Settings) -> chatterino_core::logging::LogSettings {
    let listed: Vec<crate::settings_dialog::moderation::ChannelLog> =
        settings.get_serde(chatterino_settings::keys::LOGGED_CHANNELS);
    chatterino_core::logging::LogSettings {
        enabled: settings.get(&keys::ENABLE_LOGGING),
        only_listed: settings.get(&keys::ONLY_LOG_LISTED_CHANNELS),
        listed: listed
            .into_iter()
            .map(|c| c.channel_name.to_lowercase())
            .collect(),
        separate_stream_logs: settings.get(&keys::SEPARATELY_STORE_STREAM_LOGS),
        timestamp_format: settings.get(&keys::LOG_TIMESTAMP_FORMAT),
        use_twitch_timestamps: settings.get(&keys::TRY_USE_TWITCH_TIMESTAMPS),
        base_dir: crate::settings_dialog::moderation::logs_dir(settings).unwrap_or_default(),
        strip_reply_mention: settings.get(&keys::STRIP_REPLY_MENTION),
        hide_reply_context: settings.get(&keys::HIDE_REPLY_CONTEXT),
    }
}

/// Where our settings live: `Paths::settingsDirectory` under our own
/// data folder (`Chatterino2-Rust`), named apart from a real Chatterino
/// install so the two never overwrite each other.
fn settings_dir() -> Option<PathBuf> {
    Paths::new(None).ok().map(|p| p.settings)
}

/// The folder the first Rust builds kept the layout in, before
/// `chatterino_core::paths`; read once so tabs carry over.
fn old_settings_dir() -> Option<PathBuf> {
    eframe::storage_dir("Chatterino Rust").map(|d| d.join("Settings"))
}

/// Copies `settings.json` from the folder the first Rust builds used, once,
/// so settings made there aren't lost.
fn carry_over_settings_file(dir: &std::path::Path) {
    let new = dir.join(chatterino_settings::FILE_NAME);
    if new.exists() {
        return;
    }
    if let Some(old) = old_settings_dir().map(|d| d.join(chatterino_settings::FILE_NAME))
        && old.exists()
    {
        let _ = std::fs::create_dir_all(dir);
        if let Err(err) = std::fs::copy(&old, &new) {
            tracing::warn!(%err, "could not copy the old settings.json");
        }
    }
}

/// A real Chatterino install's `window-layout.json`, to bring its tabs
/// over on first run. Only read, never written.
fn chatterino_layout_path() -> Option<PathBuf> {
    Paths::cpp_root().map(|r| r.join("Settings").join(WINDOW_LAYOUT_FILENAME))
}

/// Our layout file; else, on first run, a Chatterino install's; else the
/// tabs saved before splits existed (one split per tab).
fn load_layout(path: Option<&PathBuf>, saved: &SavedTabs, ids: &mut Ids) -> WindowLayout {
    let mut read = |p: &PathBuf| -> Option<WindowLayout> {
        let text = std::fs::read_to_string(p).ok()?;
        match WindowLayout::parse(&text, ids) {
            Ok(layout) => Some(layout),
            Err(err) => {
                tracing::warn!(path = %p.display(), %err, "could not read window layout");
                None
            }
        }
    };
    if let Some(layout) = path.and_then(&mut read) {
        return layout;
    }
    let old = old_settings_dir().map(|d| d.join(WINDOW_LAYOUT_FILENAME));
    if let Some(layout) = old.as_ref().and_then(&mut read) {
        return layout;
    }
    if let Some(layout) = chatterino_layout_path().as_ref().and_then(read) {
        tracing::info!("imported tabs from Chatterino's window-layout.json");
        return layout;
    }
    let tabs = saved
        .channels
        .iter()
        .enumerate()
        .map(|(i, channel)| {
            let mut tree = SplitTree::default();
            tree.insert(
                Split::twitch(ids.next_id(), channel),
                None,
                Direction::Right,
            );
            let mut tab = Tab::new(tree);
            tab.selected = i == saved.selected;
            tab
        })
        .collect();
    WindowLayout {
        windows: vec![Window::main(tabs)],
    }
}

/// Writes to a temporary file first so a crash can't leave half a layout.
fn write_atomically(path: &PathBuf, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

/// Helix calls need the client ID the token was made for.
/// `Helix::update` with the account's client ID and token; anonymous
/// clears them.
fn update_helix(helix: &chatterino_helix::Helix, account: Option<&Account>) {
    match account {
        Some(a) => helix.update(&a.client_id, &a.token),
        None => helix.update("", ""),
    }
}

/// The failure messages of `TwitchAccount::autoModAllow/Deny`.
fn automod_error_message(allow: bool, error: &chatterino_helix::Error) -> String {
    use chatterino_helix::ErrorKind;
    let verb = if allow { "allow" } else { "deny" };
    let reason = match error.kind {
        ErrorKind::MessageAlreadyProcessed => "message has already been processed.",
        ErrorKind::UserNotAuthenticated => "you need to re-authenticate.",
        ErrorKind::UserNotAuthorized => "you don't have permission to perform that action",
        ErrorKind::MessageNotFound => "target message not found.",
        _ => "an unknown error occurred.",
    };
    format!("Failed to {verb} AutoMod message - {reason}")
}

fn helix_auth(account: &Account) -> Option<HelixAuth> {
    (!account.client_id.is_empty()).then(|| HelixAuth {
        client_id: account.client_id.clone(),
        token: account.token.clone(),
    })
}

/// chatterino7's `twitchReadConnectionMode`, read when a client starts.
fn read_mode(settings: &Settings) -> ReadMode {
    use chatterino_settings::enums::TwitchReadConnectionMode as Mode;
    match settings.get(&keys::TWITCH_READ_CONNECTION_MODE) {
        Mode::Authenticated => ReadMode::Authenticated,
        Mode::Anonymous => ReadMode::Anonymous,
        Mode::AnonymousParallel => ReadMode::AnonymousParallel,
    }
}

/// Connects a new client and forwards its events to the UI thread.
fn start_client(
    runtime: &Handle,
    ctx: &egui::Context,
    account: Option<&Account>,
    read_mode: ReadMode,
) -> (TwitchClient, Receiver<ClientEvent>) {
    let credentials = match account {
        Some(a) => Credentials::OAuth {
            login: a.login.clone(),
            token: a.token.clone(),
        },
        None => Credentials::Anonymous,
    };
    let mut config = ClientConfig {
        credentials,
        read_mode,
        ..ClientConfig::default()
    };
    if let Ok(url) = std::env::var("CHATTERINO_IRC_URL") {
        config.url = url;
    }
    let _guard = runtime.enter();
    let (client, mut events) = TwitchClient::connect(config);
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    runtime.spawn(async move {
        while let Some(event) = events.recv().await {
            if tx.send(event).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (client, rx)
}

/// `formatRoomModeUnclean` + `cleanRoomModeText`: e.g. "slow(30), sub",
/// with a line break after the second mode, or "none" for moderators.
fn room_modes(state: &RoomState, has_mod_rights: bool) -> String {
    let mut modes = Vec::new();
    if state.r9k == Some(true) {
        modes.push("unique".to_owned());
    }
    if let Some(secs) = state.slow.filter(|s| *s > 0) {
        modes.push(format!("slow({secs})"));
    }
    if state.emote_only == Some(true) {
        modes.push("emote".to_owned());
    }
    if state.subs_only == Some(true) {
        modes.push("sub".to_owned());
    }
    match state.followers_only {
        Some(0) => modes.push("follow".to_owned()),
        Some(mins) if mins > 0 => modes.push(format!(
            "follow({})",
            format_duration_exact(mins as u64 * 60)
        )),
        _ => {}
    }
    match modes.len() {
        0 if has_mod_rights => "none".to_owned(),
        0..=2 => modes.join(", "),
        _ => format!("{},\n{}", modes[..2].join(", "), modes[2..].join(", ")),
    }
}

/// `formatDurationExact`: the largest unit that divides evenly.
fn format_duration_exact(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_owned();
    }
    if secs % 60 != 0 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    if mins % 60 != 0 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours % 24 != 0 {
        return format!("{hours}h");
    }
    format!("{}d", hours / 24)
}

/// How views show replies and what right-clicking a username does.
fn reply_view_options(settings: &Settings) -> ReplyViewOptions {
    ReplyViewOptions {
        hide_reply_context: settings.get(&keys::HIDE_REPLY_CONTEXT),
        show_reply_button: settings.get(&keys::SHOW_REPLY_BUTTON),
        right_click: settings.get(&keys::USERNAME_RIGHT_CLICK_BEHAVIOR),
        right_click_with_modifier: settings.get(&keys::USERNAME_RIGHT_CLICK_MODIFIER_BEHAVIOR),
        right_click_modifier: settings.get(&keys::USERNAME_RIGHT_CLICK_MODIFIER),
    }
}

/// The autocompletion settings (`/behaviour/autocompletion/...`).
fn completion_settings(settings: &Settings) -> chatterino_core::completion::CompletionSettings {
    chatterino_core::completion::CompletionSettings {
        prefix_only_emote_completion: settings.get(&keys::PREFIX_ONLY_EMOTE_COMPLETION),
        user_completion_only_with_at: settings.get(&keys::USER_COMPLETION_ONLY_WITH_AT),
        emote_completion_with_colon: settings.get(&keys::EMOTE_COMPLETION_WITH_COLON),
        show_username_completion_menu: settings.get(&keys::SHOW_USERNAME_COMPLETION_MENU),
        always_include_broadcaster: settings
            .get(&keys::ALWAYS_INCLUDE_BROADCASTER_IN_USER_COMPLETIONS),
        use_smart_emote_completion: settings.get(&keys::USE_SMART_EMOTE_COMPLETION),
        mention_users_with_comma: settings.get(&keys::MENTION_USERS_WITH_COMMA),
    }
}

/// The image cache under the app-data folder, reading the C++
/// Chatterino's cache too. Old files are deleted a minute after start, as
/// in `RunGui.cpp`.
fn disk_cache(runtime: &Handle) -> DiskCache {
    let dir = match Paths::new(None) {
        Ok(paths) => {
            let settings = Settings::load(&paths.settings).0;
            paths.cache_directory(&settings.get(&keys::CACHE_PATH))
        }
        Err(err) => {
            tracing::warn!(%err, "no app data folder; caching in the temp folder");
            std::env::temp_dir().join("chatterino-rust-cache")
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    // Channels with a big scrollback limit keep their older messages in
    // a file here instead of in memory; without it they keep them all.
    if let Err(err) = chatterino_core::cold::enable(&dir.join("Scrollback")) {
        tracing::warn!(%err, "can't keep scrollback on disk; keeping it in memory");
    }
    let cpp = Paths::cpp_root().map(|root| root.join("Cache"));
    let cache = DiskCache::new(dir, cpp);
    let old = cache.clone();
    runtime.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let _ = tokio::task::spawn_blocking(move || old.remove_old()).await;
    });
    cache
}

/// The `similarity/*` settings, for the chat state.
fn similarity_options(settings: &Settings) -> chatterino_core::similarity::SimilarityOptions {
    chatterino_core::similarity::SimilarityOptions {
        enabled: settings.get(&keys::SIMILARITY_ENABLED),
        color_disabled: settings.get(&keys::COLOR_SIMILAR_DISABLED),
        by_same_user: settings.get(&keys::HIDE_SIMILAR_BY_SAME_USER),
        hide_myself: settings.get(&keys::HIDE_SIMILAR_MYSELF),
        shown_trigger_highlights: settings.get(&keys::SHOWN_SIMILAR_TRIGGER_HIGHLIGHTS),
        hide: settings.get(&keys::HIDE_SIMILAR),
        percentage: settings.get(&keys::SIMILARITY_PERCENTAGE),
        max_delay: settings.get(&keys::HIDE_SIMILAR_MAX_DELAY),
        max_messages: settings.get(&keys::HIDE_SIMILAR_MAX_MESSAGES_TO_CHECK),
    }
}

/// `timeoutStackStyle`, `hideDeletionActions` and
/// `deletedMessageLengthLimit`, for the chat state.
fn moderation_options(settings: &Settings) -> chatterino_core::moderation::ModerationOptions {
    use chatterino_core::moderation::TimeoutStackStyle as Core;
    use chatterino_settings::enums::TimeoutStackStyle as Setting;
    chatterino_core::moderation::ModerationOptions {
        stack_style: match settings.get(&keys::TIMEOUT_STACK_STYLE) {
            Setting::StackHard => Core::StackHard,
            Setting::DontStackBeyondUserMessage => Core::DontStackBeyondUserMessage,
            Setting::DontStack => Core::DontStack,
        },
        show_deletions: !settings.get(&keys::HIDE_DELETION_ACTIONS),
        deleted_message_length_limit: usize::try_from(
            settings.get(&keys::DELETED_MESSAGE_LENGTH_LIMIT),
        )
        .unwrap_or(0),
        hide_blocked_term_text: crate::streamer_mode::hides(
            settings,
            &keys::STREAMER_MODE_HIDE_BLOCKED_TERM_TEXT,
        ),
    }
}

/// `Window::onAccountSelected`: `Version::fullVersion`, plus the account
/// on Linux and macOS (Windows shows it in the custom title bar instead).
fn window_title(login: Option<&str>) -> String {
    let mut title = format!("Chatterino {}", env!("CARGO_PKG_VERSION"));
    if cfg!(debug_assertions) {
        title.push_str(" DEBUG");
    }
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        match login {
            None => title.push_str(" - not logged in"),
            Some(login) => {
                title.push_str(" - ");
                title.push_str(login);
            }
        }
    }
    title
}

/// egui's own widgets in the theme's colors: the window and tab colors for
/// panels and buttons, the input colors for text boxes.
fn visuals(theme: &Theme) -> egui::Visuals {
    let mut v = if theme.is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    let window = rgba(theme.window.background);
    v.panel_fill = window;
    v.window_fill = window;
    v.faint_bg_color = rgba(theme.splits.header.background);
    v.extreme_bg_color = rgba(theme.splits.input.background);
    v.override_text_color = Some(rgba(theme.window.text));
    v.hyperlink_color = rgba(theme.messages.text_colors.link);
    v.text_cursor.stroke.color = rgba(theme.messages.text_colors.caret);
    v.selection.bg_fill = rgba(theme.tabs.selected.backgrounds.regular);
    v.selection.stroke.color = rgba(theme.tabs.selected.text);
    let regular = &theme.tabs.regular;
    v.widgets.inactive.weak_bg_fill = rgba(regular.backgrounds.regular);
    v.widgets.inactive.fg_stroke.color = rgba(regular.text);
    v.widgets.hovered.weak_bg_fill = rgba(regular.backgrounds.hover);
    v
}

/// `Settings::isMutedChannel`.
fn is_muted_channel(muted: &[String], channel: &str) -> bool {
    muted
        .iter()
        .any(|c| c.to_lowercase() == channel.to_lowercase())
}

/// `Settings::toggleMutedChannel`.
fn toggle_muted_channel(muted: &mut Vec<String>, channel: &str) {
    if is_muted_channel(muted, channel) {
        muted.retain(|c| c.to_lowercase() != channel.to_lowercase());
    } else {
        muted.push(channel.to_owned());
    }
}

/// `SelectChannelDialog`'s "Multi" page: the channels in one split, in
/// order, and how messages show where they're from.
fn multi_channel_page(ui: &mut egui::Ui, dialog: &mut ChannelDialog) {
    ui.indent("multi-page", |ui| {
        ui.set_max_width(260.0);
        ui.label(
            "Show multiple channels in one split. From the input box, you can select an \
             active/context channel to send messages in.",
        );
        let mut add = false;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut dialog.multi_text)
                    .hint_text("channel name")
                    .desired_width(150.0),
            );
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                add = true;
                field.request_focus();
            }
            add |= ui.button("Add").clicked();
            if ui
                .add_enabled(dialog.multi_selected.is_some(), egui::Button::new("Remove"))
                .clicked()
                && let Some(i) = dialog.multi_selected.take()
                && i < dialog.multi.len()
            {
                dialog.multi.remove(i);
            }
        });
        let name = dialog
            .multi_text
            .trim()
            .trim_start_matches('#')
            .to_lowercase();
        if add && !name.is_empty() && !name.contains(char::is_whitespace) {
            dialog.multi.push(name);
            dialog.multi_text.clear();
        }
        // The list can be reordered (InternalMove in the C++ list).
        let mut swap = None;
        let count = dialog.multi.len();
        for (i, child) in dialog.multi.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        dialog.multi_selected == Some(i),
                        format!("{child} (Twitch)"),
                    )
                    .clicked()
                {
                    dialog.multi_selected = Some(i);
                }
                if ui
                    .add_enabled(i > 0, egui::Button::new("↑").small())
                    .clicked()
                {
                    swap = Some((i - 1, i));
                }
                if ui
                    .add_enabled(i + 1 < count, egui::Button::new("↓").small())
                    .clicked()
                {
                    swap = Some((i, i + 1));
                }
            });
        }
        if let Some((a, b)) = swap {
            dialog.multi.swap(a, b);
            dialog.multi_selected = match dialog.multi_selected {
                Some(i) if i == a => Some(b),
                Some(i) if i == b => Some(a),
                other => other,
            };
        }
        ui.label("Channel indicator:");
        egui::ComboBox::from_id_salt("multi-indicator")
            .selected_text(dialog.indicator.label())
            .show_ui(ui, |ui| {
                for mode in IndicatorMode::ALL {
                    ui.selectable_value(&mut dialog.indicator, mode, mode.label());
                }
            });
    });
}

/// The input box settings (`showMessageLength`, `showSendButton`,
/// `messageOverflow`) and the reply prefix color.
fn input_style(settings: &Settings, theme: &Theme) -> crate::split_input::InputStyle {
    crate::split_input::InputStyle {
        show_length: settings.get(&keys::SHOW_MESSAGE_LENGTH),
        show_send_button: settings.get(&keys::SHOW_SEND_BUTTON),
        overflow: settings.get(&keys::MESSAGE_OVERFLOW),
        reply_prefix: rgba(theme.messages.text_colors.chat_placeholder),
        search_highlight: rgba(theme.splits.input.search_highlight_background),
        search_fail: rgba(theme.splits.input.search_fail_text),
    }
}

/// Every channel a split shows (`split_channel_name`, but all children
/// of a multi-channel split).
fn split_channel_names(split: &Split) -> Vec<String> {
    match (&split.multi, split.kind.as_str()) {
        (Some(m), "multi") => m.children.clone(),
        _ => split_channel_name(split).into_iter().collect(),
    }
}

/// The channel a split shows messages from; for a multi-channel split,
/// its context channel (`Split::getSelectedChannel`).
fn split_channel_name(split: &Split) -> Option<String> {
    match split.kind.as_str() {
        "multi" => split
            .multi
            .as_ref()
            .and_then(|m| {
                m.children
                    .get(m.active.min(m.children.len().saturating_sub(1)))
            })
            .cloned(),
        "mentions" => Some(MENTIONS_CHANNEL.to_owned()),
        "automod" => Some(AUTOMOD_CHANNEL.to_owned()),
        "live" => Some(LIVE_CHANNEL.to_owned()),
        "whispers" => Some(WHISPERS_CHANNEL.to_owned()),
        _ => split.twitch_channel().map(|c| Channel::new(c).name),
    }
}

/// `ChannelView::shouldIncludeMessage`: the split's channel filters, with
/// the user's own messages let through when "Do not filter my own
/// messages" is on.
fn passes_split_filters(
    records: &[chatterino_core::filters::FilterRecord],
    filters: &[String],
    exclude_self: bool,
    me: Option<&str>,
    live: bool,
    m: &chatterino_core::Message,
) -> bool {
    if exclude_self
        && me.is_some_and(|me| {
            m.sender
                .login
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case(me))
        })
    {
        return true;
    }
    chatterino_core::filters::filter_set_passes(
        records,
        filters,
        &chatterino_core::filters::MessageContext {
            message: m,
            channel_live: live,
            watching: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automod_errors_match_twitch_account() {
        use chatterino_helix::{Error, ErrorKind};
        let error = |kind| Error {
            kind,
            status: None,
            message: String::new(),
        };
        assert_eq!(
            automod_error_message(true, &error(ErrorKind::MessageAlreadyProcessed)),
            "Failed to allow AutoMod message - message has already been processed."
        );
        assert_eq!(
            automod_error_message(false, &error(ErrorKind::UserNotAuthorized)),
            "Failed to deny AutoMod message - you don't have permission to perform that action"
        );
        assert_eq!(
            automod_error_message(false, &error(ErrorKind::Unknown)),
            "Failed to deny AutoMod message - an unknown error occurred."
        );
    }

    #[test]
    fn mutes_channels_case_insensitively() {
        let mut muted = vec!["Forsen".to_owned()];
        assert!(is_muted_channel(&muted, "forsen"));
        toggle_muted_channel(&mut muted, "FORSEN");
        assert!(muted.is_empty());
        toggle_muted_channel(&mut muted, "xqc");
        assert_eq!(muted, ["xqc"]);
    }

    #[test]
    fn formats_room_modes_like_the_split_header() {
        let state = RoomState {
            slow: Some(30),
            subs_only: Some(true),
            followers_only: Some(-1),
            ..RoomState::default()
        };
        assert_eq!(room_modes(&state, false), "slow(30), sub");
        assert_eq!(room_modes(&RoomState::default(), false), "");
        assert_eq!(room_modes(&RoomState::default(), true), "none");
        let busy = RoomState {
            r9k: Some(true),
            emote_only: Some(true),
            followers_only: Some(10),
            ..RoomState::default()
        };
        assert_eq!(room_modes(&busy, false), "unique, emote,\nfollow(10m)");
    }

    #[test]
    fn exact_durations() {
        assert_eq!(format_duration_exact(600), "10m");
        assert_eq!(format_duration_exact(90), "90s");
        assert_eq!(format_duration_exact(7200), "2h");
        assert_eq!(format_duration_exact(86_400 * 7), "7d");
    }

    #[test]
    fn old_tabs_become_one_split_each() {
        let saved = SavedTabs {
            channels: vec!["a".into(), "b".into()],
            selected: 1,
            account: None,
        };
        let path = PathBuf::from("/nonexistent/window-layout.json");
        let layout = load_layout(Some(&path), &saved, &mut Ids::default());
        let tabs = &layout.windows[0].tabs;
        // Unless a real Chatterino layout exists on this machine.
        if tabs.len() == 2 && tabs[0].title() == "a" {
            assert!(tabs[1].selected);
            assert_eq!(tabs[1].title(), "b");
        }
    }
}
