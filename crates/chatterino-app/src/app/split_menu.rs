//! The split header's main menu (`SplitHeader::createMainMenu`): drawing
//! the entries from `chatterino_core::split_menu` and running what was
//! picked, plus the "How to..." example windows.

use chatterino_core::Channel;
use chatterino_core::layout::{Split, SplitId};
use chatterino_core::split_menu::{self, MenuAction, MenuContext, MenuEntry};
use chatterino_settings::hotkeys::{Category, Hotkeys};
use chatterino_settings::keys;
use eframe::egui;

use super::{ChatterinoApp, split_channel_name};
use crate::settings_dialog::notifications::TWITCH_CHANNELS;

/// An open "How to..." window (`showTutorialVideo`). The GIF plays like
/// a `QMovie`: one frame decoded at a time, since all of them at once
/// would take tens of MB.
pub struct Tutorial {
    title: &'static str,
    description: &'static str,
    gif: &'static [u8],
    frames: Option<image::Frames<'static>>,
    texture: Option<egui::TextureHandle>,
    next_frame: f64,
}

impl Tutorial {
    fn new(title: &'static str, description: &'static str, gif: &'static [u8]) -> Self {
        Self {
            title,
            description,
            gif,
            frames: None,
            texture: None,
            next_frame: 0.0,
        }
    }

    /// Shows the next frame once the current one's delay is over,
    /// starting again after the last.
    fn advance(&mut self, ctx: &egui::Context, now: f64) {
        use image::AnimationDecoder;
        if self.texture.is_some() && now < self.next_frame {
            return;
        }
        for _ in 0..2 {
            if self.frames.is_none() {
                let Ok(decoder) =
                    image::codecs::gif::GifDecoder::new(std::io::Cursor::new(self.gif))
                else {
                    // Don't retry every frame.
                    self.next_frame = now + 1.0;
                    return;
                };
                self.frames = Some(decoder.into_frames());
            }
            match self.frames.as_mut().and_then(Iterator::next) {
                Some(Ok(frame)) => {
                    let (num, den) = frame.delay().numer_denom_ms();
                    let delay_ms = if den == 0 {
                        100.0
                    } else {
                        f64::from(num) / f64::from(den)
                    };
                    let delay_ms = if delay_ms <= 10.0 { 100.0 } else { delay_ms };
                    let buffer = frame.into_buffer();
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [buffer.width() as usize, buffer.height() as usize],
                        buffer.as_raw(),
                    );
                    match &mut self.texture {
                        Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                        None => {
                            self.texture = Some(ctx.load_texture(
                                "split-tutorial",
                                image,
                                egui::TextureOptions::LINEAR,
                            ))
                        }
                    }
                    self.next_frame = now + delay_ms / 1000.0;
                    return;
                }
                // The end (or a broken frame): start over.
                _ => self.frames = None,
            }
        }
        // Nothing decodes: try again later rather than every frame.
        self.next_frame = now + 1.0;
    }
}

/// The shortcut text of a menu action (`getDisplaySequence`).
fn shortcut(hotkeys: &Hotkeys, action: MenuAction) -> String {
    let Some(hotkey) = split_menu::hotkey_for(action) else {
        return String::new();
    };
    let category = if hotkey.window {
        Category::Window
    } else {
        Category::Split
    };
    let (name, arguments) = (hotkey.action, hotkey.arguments);
    if arguments.is_empty() {
        return hotkeys.display_sequence(category, name, None).to_string();
    }
    arguments
        .iter()
        .map(|args| {
            hotkeys
                .display_sequence(category, name, Some(args))
                .to_string()
        })
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

/// Draws menu entries; returns the action picked.
pub fn menu_ui(ui: &mut egui::Ui, entries: &[MenuEntry]) -> Option<MenuAction> {
    let mut picked = None;
    for entry in entries {
        match entry {
            MenuEntry::Separator => {
                ui.separator();
            }
            MenuEntry::Submenu { label, entries } => {
                ui.menu_button(label, |ui| {
                    if let Some(a) = menu_ui(ui, entries) {
                        picked = Some(a);
                    }
                });
            }
            MenuEntry::Item {
                label,
                shortcut,
                action,
                checked: Some(on),
            } => {
                let mut on = *on;
                let response = ui.checkbox(&mut on, label.as_str());
                let response = if shortcut.is_empty() {
                    response
                } else {
                    response.on_hover_text(shortcut.as_str())
                };
                if response.clicked() {
                    picked = Some(*action);
                    ui.close();
                }
            }
            MenuEntry::Item {
                label,
                shortcut,
                action,
                checked: None,
            } => {
                if ui
                    .add(egui::Button::new(label.as_str()).shortcut_text(shortcut.as_str()))
                    .clicked()
                {
                    picked = Some(*action);
                    ui.close();
                }
            }
        }
    }
    picked
}

impl ChatterinoApp {
    /// The entries of a split's main menu, built when it opens.
    pub(super) fn split_menu_entries(&self, split: &Split) -> Vec<MenuEntry> {
        let selected = split_channel_name(split);
        let twitch_name = match split.kind.as_str() {
            "twitch" | "multi" => selected.clone(),
            _ => None,
        };
        let channel = twitch_name
            .as_deref()
            .and_then(|c| self.session.state.channel(c));
        let (children, active): (&[String], usize) = match &split.multi {
            Some(m) if split.kind == "multi" => (&m.children, m.active),
            _ => (&[], 0),
        };
        let ctx = MenuContext {
            kind: &split.kind,
            is_twitch: twitch_name.is_some(),
            has_mod_rights: channel.is_some_and(|c| self.has_mod_rights(c)),
            live: channel.is_some_and(|c| c.live.status.live),
            has_custom_player: !self
                .session
                .settings
                .get(&keys::CUSTOM_URI_SCHEME)
                .is_empty(),
            notified: twitch_name.as_deref().is_some_and(|name| {
                split_menu::is_notified(
                    &self
                        .session
                        .settings
                        .get_serde::<Vec<String>>(TWITCH_CHANNELS),
                    name,
                )
            }),
            muted: twitch_name.as_deref().is_some_and(|name| {
                chatterino_session::notifications::is_muted_channel(
                    &self.session.settings.get(&keys::MUTED_CHANNELS),
                    name,
                )
            }),
            mention_tab_highlights: self.session.settings.get(&keys::HIGHLIGHT_MENTIONS),
            logged_in: self.session.account.is_some(),
            can_reload_emotes: true,
            multi_children: children,
            multi_active: active,
        };
        split_menu::main_menu(&ctx, &|a| shortcut(&self.hotkeys, a))
    }

    /// Runs what was picked in a split's main menu.
    pub(super) fn split_menu_action(&mut self, id: SplitId, action: MenuAction) {
        let Some(split) = self.find_split(id).cloned() else {
            return;
        };
        let selected = split_channel_name(&split);
        let twitch_name = match split.kind.as_str() {
            "twitch" | "multi" => selected.clone(),
            _ => None,
        };
        match action {
            MenuAction::ChangeChannel => self.open_channel_dialog(id, "Change channel", false),
            MenuAction::Close => self.close_split(id),
            MenuAction::Popup => self.popup_split(id),
            MenuAction::PopupOverlay => self.show_overlay(id),
            MenuAction::Search => self.show_search(Some(id)),
            MenuAction::SetFilters => {
                self.select_filters = Some((id, split.filters.clone()));
                self.dialogs_window = self.window().uid.0;
            }
            MenuAction::SetContext(index) => {
                self.change_multichannel_context(id, Some(&index.to_string()));
            }
            MenuAction::OpenInBrowser => {
                if let Some(name) = &twitch_name {
                    open_url(&split_menu::channel_url(name));
                }
            }
            MenuAction::OpenPlayerInBrowser => {
                if let Some(name) = &twitch_name {
                    open_url(&split_menu::player_url(name));
                }
            }
            // `Split::openInStreamlink`.
            MenuAction::OpenInStreamlink => {
                if let Some(name) = &twitch_name {
                    crate::streamlink::request(name);
                }
            }
            MenuAction::OpenInCustomPlayer => {
                let scheme = self.session.settings.get(&keys::CUSTOM_URI_SCHEME);
                if let Some(url) = twitch_name
                    .as_deref()
                    .and_then(|name| split_menu::custom_player_url(&scheme, name))
                {
                    open_url(&url);
                }
            }
            MenuAction::OpenModView => {
                if let Some(name) = &twitch_name {
                    open_url(&split_menu::mod_view_url(name));
                }
            }
            // `twitchChannel->createClip({}, {})`: what a bare /clip does.
            MenuAction::CreateClip => {
                if let Some(name) = &twitch_name {
                    self.run_command(id, name, "/clip");
                }
            }
            MenuAction::ToggleModerationMode => {
                self.set_moderation_mode(id, !split.moderation_mode);
            }
            MenuAction::OpenWhispersInBrowser => {
                if let Some(account) = &self.session.account {
                    open_url(&split_menu::whispers_url(&account.login));
                }
            }
            MenuAction::Subscribe => {
                if let Some(name) = &twitch_name {
                    open_url(&split_menu::subscription_url(name));
                }
            }
            MenuAction::FollowedChannels => self.followed_channels.open(),
            MenuAction::Reconnect => self.reconnect(),
            // SplitHeader::reloadChannelEmotes
            MenuAction::ReloadChannelEmotes => {
                if let Some(name) = &twitch_name {
                    self.session
                        .emotes
                        .reload_channel_emotes(name, std::time::Instant::now());
                }
            }
            MenuAction::ExplainMoving => {
                self.tutorial = Some(Tutorial::new(
                    "Moving",
                    "Hold <Ctrl+Alt> to move splits.\n\nExample:",
                    include_bytes!("../../../../resources/examples/moving.gif"),
                ));
            }
            MenuAction::ExplainSplitting => {
                self.tutorial = Some(Tutorial::new(
                    "Splitting",
                    "Hold <Ctrl+Alt> to add new splits.\n\nExample:",
                    include_bytes!("../../../../resources/examples/splitting.gif"),
                ));
            }
            MenuAction::ToggleMentionTabHighlights => {
                let on = self.session.settings.get(&keys::HIGHLIGHT_MENTIONS);
                self.session.settings.set(&keys::HIGHLIGHT_MENTIONS, !on);
                self.session.settings.save();
            }
            MenuAction::ChatterList => self.open_chatter_list(id),
            MenuAction::ToggleNotify => {
                if let Some(name) = &twitch_name {
                    let mut list = self
                        .session
                        .settings
                        .get_serde::<Vec<String>>(TWITCH_CHANNELS);
                    split_menu::toggle_notification(&mut list, name);
                    self.session.settings.set_serde(TWITCH_CHANNELS, &list);
                    self.session.settings.save();
                }
            }
            MenuAction::ToggleMuted => {
                if let Some(name) = &twitch_name {
                    let mut muted = self.session.settings.get(&keys::MUTED_CHANNELS);
                    chatterino_session::notifications::toggle_muted_channel(
                        &mut muted,
                        &Channel::new(name).name,
                    );
                    self.session.settings.set(&keys::MUTED_CHANNELS, muted);
                    self.session.settings.save();
                }
            }
            MenuAction::ClearMessages => {
                let merged = (split.kind == "multi")
                    .then(|| self.multi.get(&id))
                    .flatten()
                    .map(|m| &m.channel);
                let shown = merged.or_else(|| {
                    selected
                        .as_deref()
                        .and_then(|n| self.session.state.channel(n))
                });
                if let Some(channel) = shown {
                    self.chat_view.clear_messages(id, channel);
                }
            }
        }
    }

    /// The split that split hotkeys act on: the focused one, when it is in
    /// the selected tab, the last click was on the splits, and no text box
    /// other than its input has the keyboard.
    pub(super) fn hotkey_split(&self, ctx: &egui::Context) -> Option<SplitId> {
        let id = self.focused?;
        if !self.splits_have_keyboard
            || self.settings_dialog.is_open()
            || self.notebook_modal_open()
        {
            return None;
        }
        let tab = &self.window().tabs[self.selected_tab_index()];
        if !tab.splits.splits().iter().any(|s| s.id == id) {
            return None;
        }
        let input = self.inputs.get(&id).and_then(|i| i.text_id());
        let focused_widget = ctx.memory(|m| m.focused());
        (focused_widget.is_none() || focused_widget == input).then_some(id)
    }

    /// A split hotkey (`Split::addShortcuts`) for the focused split. The
    /// notification and mute hotkeys take `on`, `off` or `toggle`.
    pub(super) fn split_hotkey(&mut self, id: SplitId, name: &str, args: &[String]) {
        let Some(split) = self.find_split(id) else {
            return;
        };
        let is_whispers = split.kind == "whispers";
        let moderation_mode = split.moderation_mode;
        let twitch_name = match split.kind.as_str() {
            "twitch" | "multi" => split_channel_name(split),
            _ => None,
        };
        let mode = split_menu::Toggle::from_arg(args.first().map(String::as_str));
        let action = match name {
            "delete" => MenuAction::Close,
            "changeChannel" => MenuAction::ChangeChannel,
            "reconnect" => MenuAction::Reconnect,
            "pickFilters" => MenuAction::SetFilters,
            "openInBrowser" if is_whispers => MenuAction::OpenWhispersInBrowser,
            "openInBrowser" => MenuAction::OpenInBrowser,
            "openInCustomPlayer" => MenuAction::OpenInCustomPlayer,
            "openPlayerInBrowser" => MenuAction::OpenPlayerInBrowser,
            "openInStreamlink" => MenuAction::OpenInStreamlink,
            "openViewerList" => MenuAction::ChatterList,
            "popupOverlay" => MenuAction::PopupOverlay,
            "toggleOverlayInertia" => {
                self.toggle_overlay_inertia(id, args.first().map(String::as_str));
                return;
            }
            "clearMessages" => MenuAction::ClearMessages,
            "openModView" => MenuAction::OpenModView,
            "createClip" => {
                // "Cannot create clips in a non-Twitch channel."
                if twitch_name.is_none() {
                    return;
                }
                MenuAction::CreateClip
            }
            "setModerationMode" => {
                // "Cannot set moderation mode in a non-Twitch channel."
                if twitch_name.is_none() {
                    return;
                }
                let on = match mode {
                    split_menu::Toggle::On => true,
                    split_menu::Toggle::Off => false,
                    split_menu::Toggle::Toggle => !moderation_mode,
                };
                self.set_moderation_mode(id, on);
                return;
            }
            "openSubscriptionPage" => MenuAction::Subscribe,
            "setChannelNotification" => {
                if let Some(name) = twitch_name {
                    let mut list = self
                        .session
                        .settings
                        .get_serde::<Vec<String>>(TWITCH_CHANNELS);
                    split_menu::set_notification(&mut list, &name, mode);
                    self.session.settings.set_serde(TWITCH_CHANNELS, &list);
                    self.session.settings.save();
                }
                return;
            }
            "setHighlightSounds" => {
                if let Some(name) = twitch_name {
                    let mut muted = self.session.settings.get(&keys::MUTED_CHANNELS);
                    split_menu::set_muted(&mut muted, &name, mode);
                    self.session.settings.set(&keys::MUTED_CHANNELS, muted);
                    self.session.settings.save();
                }
                return;
            }
            _ => return,
        };
        self.split_menu_action(id, action);
    }

    /// `Split::setModerationMode`: buttons appear in front of messages
    /// and the header icon changes.
    pub(super) fn set_moderation_mode(&mut self, id: SplitId, on: bool) {
        if let Some(split) = self.split_mut(id) {
            split.moderation_mode = on;
        }
    }

    /// `TwitchChannel::reconnect` → `TwitchIrcServer::connect`: a fresh
    /// connection that joins every channel again.
    fn reconnect(&mut self) {
        self.session.reconnect();
    }

    /// The open "How to..." window.
    pub(super) fn tutorial_ui(&mut self, ctx: &egui::Context) {
        let Some(tutorial) = &mut self.tutorial else {
            return;
        };
        let now = ctx.input(|i| i.time);
        tutorial.advance(ctx, now);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
            (tutorial.next_frame - now).max(0.01),
        ));
        let mut open = true;
        egui::Window::new(format!("Rusterino - {}", tutorial.title))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(tutorial.description);
                if let Some(texture) = &tutorial.texture {
                    ui.image((texture.id(), texture.resolution_vec2()));
                }
            });
        if !open {
            self.tutorial = None;
        }
    }
}

fn open_url(url: &str) {
    if let Err(err) = webbrowser::open(url) {
        tracing::warn!("could not open {url}: {err}");
    }
}
