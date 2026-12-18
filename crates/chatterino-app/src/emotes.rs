//! Loads emote lists and badges in the background.
//!
//! Global emotes and badges load at startup (`Application::initialize`,
//! `TwitchBadges::loadTwitchBadges`). A channel's emotes and badges load
//! once its room ID is known from `ROOMSTATE`
//! (`TwitchChannel::roomIdChanged`). Messages that arrive earlier show
//! those emotes as text, as in Chatterino.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use chatterino_core::{ChatState, EmoteSets};
use chatterino_providers::badges::{self, ExternalBadge, FfzBadgeList};
use chatterino_providers::twitch::{BadgeImage, BadgeSets, HelixAuth};
use chatterino_providers::{EmoteMap, FetchError, Provider, bttv, ffz, seventv, twitch};
use eframe::egui;
use tokio::runtime::Handle;

/// Badge images: the channel's own first, then global ones
/// (`TwitchChannel::twitchBadge`, then `TwitchBadges::badge`).
#[derive(Default)]
pub struct Badges {
    pub global: BadgeSets,
    pub channels: HashMap<String, BadgeSets>,
    /// 7TV name paints (the same registry as `ChatState::paints`).
    pub paints: chatterino_core::SharedPaints,
}

impl Badges {
    pub fn get(&self, channel: &str, set: &str, version: &str) -> Option<&Arc<BadgeImage>> {
        self.channels
            .get(channel)
            .and_then(|b| b.get(set, version))
            .or_else(|| self.global.get(set, version))
    }
}

enum Loaded {
    GlobalEmotes(Provider, EmoteMap),
    ChannelEmotes {
        channel: String,
        provider: Provider,
        emotes: EmoteMap,
    },
    GlobalBadges(BadgeSets),
    /// `ChatterinoBadges::loadChatterinoBadges`.
    ChatterinoBadges(HashMap<String, Arc<ExternalBadge>>),
    /// `FfzBadges::load`.
    FfzBadges(FfzBadgeList),
    /// A channel's FFZ room: emotes and badges.
    FfzRoom {
        channel: String,
        room: ffz::FfzRoom,
    },
    ChannelBadges {
        channel: String,
        badges: BadgeSets,
    },
    /// A system message for a channel, after a manual reload.
    Notice {
        channel: String,
        text: String,
    },
    /// Several results of one task, in order.
    Many(Vec<Loaded>),
}

/// How often "Reload channel emotes" may run for a channel. chatterino7
/// waits 30 seconds (`SplitHeader::reloadChannelEmotes`); Technorino
/// lowered it to one second.
pub const RELOAD_COOLDOWN: Duration = Duration::from_secs(1);

pub struct EmoteLoader {
    runtime: Handle,
    client: reqwest::Client,
    ctx: egui::Context,
    auth: Option<HelixAuth>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    /// The room ID each channel's emotes were loaded for.
    rooms: HashMap<String, String>,
    pub badges: Badges,
    /// Goes up when badges change, so layouts get redone.
    pub badge_generation: u64,
    /// When each channel's emotes were last reloaded by hand.
    last_reload: HashMap<String, Instant>,
}

impl EmoteLoader {
    pub fn new(runtime: Handle, client: reqwest::Client, ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Self {
            runtime,
            client,
            ctx,
            auth: None,
            tx,
            rx,
            rooms: HashMap::new(),
            badges: Badges {
                // Until Helix answers, and for anonymous users.
                global: BadgeSets::bundled(),
                channels: HashMap::new(),
                paints: Default::default(),
            },
            badge_generation: 0,
            last_reload: HashMap::new(),
        }
    }

    /// Helix needs an account; without one, badges come from the bundled
    /// list and channels have no sub badges.
    pub fn set_auth(&mut self, auth: Option<HelixAuth>) {
        self.auth = auth;
        self.rooms.clear();
        self.load_global_badges();
    }

    pub fn load_globals(&self) {
        let client = self.client.clone();
        self.spawn(async move {
            bttv::fetch_global(&client)
                .await
                .map(|e| Loaded::GlobalEmotes(Provider::Bttv, e))
        });
        let client = self.client.clone();
        self.spawn(async move {
            ffz::fetch_global(&client)
                .await
                .map(|e| Loaded::GlobalEmotes(Provider::Ffz, e))
        });
        let client = self.client.clone();
        self.spawn(async move {
            seventv::fetch_global(&client)
                .await
                .map(|e| Loaded::GlobalEmotes(Provider::SevenTv, e))
        });
        // Application::initialize: Chatterino and FFZ badges load once.
        let client = self.client.clone();
        self.spawn(async move {
            badges::fetch_chatterino_badges(&client)
                .await
                .map(Loaded::ChatterinoBadges)
        });
        let client = self.client.clone();
        self.spawn(async move {
            badges::fetch_ffz_badges(&client)
                .await
                .map(Loaded::FfzBadges)
        });
    }

    fn load_global_badges(&self) {
        let Some(auth) = self.auth.clone() else {
            return;
        };
        let client = self.client.clone();
        self.spawn(async move {
            twitch::fetch_global_badges(&client, &auth)
                .await
                .map(Loaded::GlobalBadges)
        });
    }

    /// The `reloadEmotes` split action and "Reload channel emotes"
    /// (`SplitHeader::reloadChannelEmotes`): fetches the channel's FFZ,
    /// BTTV and 7TV emotes again and says how it went in the channel.
    /// Does nothing within [`RELOAD_COOLDOWN`] of the last reload, or
    /// before the channel's room ID is known. Returns whether it reloaded.
    pub fn reload_channel_emotes(&mut self, channel: &str, now: Instant) -> bool {
        let Some(room_id) = self.rooms.get(channel).cloned() else {
            return false;
        };
        if self
            .last_reload
            .get(channel)
            .is_some_and(|last| now.duration_since(*last) < RELOAD_COOLDOWN)
        {
            return false;
        }
        self.last_reload.insert(channel.to_owned(), now);

        let (c, id, client) = (channel.to_owned(), room_id.clone(), self.client.clone());
        self.spawn_reload(async move {
            let room = ffz::fetch_room(&client, &id).await.map(|room| {
                let has = !room.emotes.is_empty();
                let channel = c.clone();
                (Loaded::FfzRoom { channel, room }, has)
            });
            reloaded(c, "FrankerFaceZ", room)
        });
        let (c, id, client) = (channel.to_owned(), room_id.clone(), self.client.clone());
        self.spawn_reload(async move {
            let emotes = bttv::fetch_channel(&client, &id, &c).await.map(|emotes| {
                let has = !emotes.is_empty();
                let channel = c.clone();
                let provider = Provider::Bttv;
                (
                    Loaded::ChannelEmotes {
                        channel,
                        provider,
                        emotes,
                    },
                    has,
                )
            });
            reloaded(c, "BetterTTV", emotes)
        });
        let (c, id, client) = (channel.to_owned(), room_id, self.client.clone());
        self.spawn_reload(async move {
            let emotes = seventv::fetch_channel(&client, &id).await.map(|emotes| {
                let has = !emotes.is_empty();
                let channel = c.clone();
                let provider = Provider::SevenTv;
                (
                    Loaded::ChannelEmotes {
                        channel,
                        provider,
                        emotes,
                    },
                    has,
                )
            });
            reloaded(c, "7TV", emotes)
        });
        true
    }

    /// Fetches the global Twitch badges again
    /// (`TwitchBadges::loadTwitchBadges(channel)`, which the `reloadEmotes`
    /// action calls) and says "Global Twitch badges loaded." in `channel`.
    /// Without an account the bundled badges stay.
    pub fn reload_global_badges(&self, channel: &str) {
        let Some(auth) = self.auth.clone() else {
            return;
        };
        let (c, client) = (channel.to_owned(), self.client.clone());
        self.spawn_reload(async move {
            match twitch::fetch_global_badges(&client, &auth).await {
                Ok(badges) => Loaded::Many(vec![
                    Loaded::GlobalBadges(badges),
                    Loaded::Notice {
                        channel: c,
                        text: "Global Twitch badges loaded.".to_owned(),
                    },
                ]),
                Err(err) => {
                    tracing::warn!(%err, "Failed to load global badges");
                    Loaded::Many(Vec::new())
                }
            }
        });
    }

    /// Loads a channel's emotes and badges if its room ID is new.
    pub fn load_channel(&mut self, channel: &str, room_id: &str) {
        if self.rooms.get(channel).map(String::as_str) == Some(room_id) {
            return;
        }
        self.rooms.insert(channel.to_owned(), room_id.to_owned());

        let (c, id, client) = (channel.to_owned(), room_id.to_owned(), self.client.clone());
        self.spawn(async move {
            let emotes = bttv::fetch_channel(&client, &id, &c).await;
            channel_emotes(c, Provider::Bttv, emotes)
        });
        let (c, id, client) = (channel.to_owned(), room_id.to_owned(), self.client.clone());
        self.spawn(async move {
            ffz::fetch_room(&client, &id)
                .await
                .map(|room| Loaded::FfzRoom { channel: c, room })
        });
        let (c, id, client) = (channel.to_owned(), room_id.to_owned(), self.client.clone());
        self.spawn(async move {
            channel_emotes(
                c,
                Provider::SevenTv,
                seventv::fetch_channel(&client, &id).await,
            )
        });
        if let Some(auth) = self.auth.clone() {
            let (c, id, client) = (channel.to_owned(), room_id.to_owned(), self.client.clone());
            self.spawn(async move {
                twitch::fetch_channel_badges(&client, &auth, &id)
                    .await
                    .map(|badges| Loaded::ChannelBadges { channel: c, badges })
            });
        }
    }

    /// Applies whatever finished loading. Call once per frame.
    pub fn poll(&mut self, state: &mut ChatState) {
        while let Ok(loaded) = self.rx.try_recv() {
            self.apply(state, loaded);
        }
    }

    fn apply(&mut self, state: &mut ChatState, loaded: Loaded) {
        {
            match loaded {
                Loaded::GlobalEmotes(provider, emotes) => {
                    let mut sets = state.global_emotes.clone();
                    set(&mut sets, provider, emotes);
                    state.set_global_emotes(sets);
                }
                Loaded::ChannelEmotes {
                    channel,
                    provider,
                    emotes,
                } => {
                    if let Some(c) = state.channel_mut(&channel) {
                        set(&mut c.emotes, provider, emotes);
                    }
                }
                Loaded::ChatterinoBadges(users) => {
                    if let Ok(mut b) = state.badges.write() {
                        b.set_chatterino(users);
                    }
                }
                Loaded::FfzBadges(list) => {
                    if let Ok(mut b) = state.badges.write() {
                        b.set_ffz(list);
                    }
                }
                Loaded::FfzRoom { channel, room } => {
                    if let Some(c) = state.channel_mut(&channel) {
                        set(&mut c.emotes, Provider::Ffz, room.emotes);
                        c.ffz_badges = room.badges;
                    }
                }
                Loaded::GlobalBadges(badges) => {
                    self.badges.global = badges;
                    self.badge_generation += 1;
                }
                Loaded::ChannelBadges { channel, badges } => {
                    self.badges.channels.insert(channel, badges);
                    self.badge_generation += 1;
                }
                Loaded::Notice { channel, text } => {
                    if let Some(c) = state.channel_mut(&channel) {
                        c.push(chatterino_core::Message::system(&text));
                    }
                }
                Loaded::Many(all) => {
                    for loaded in all {
                        self.apply(state, loaded);
                    }
                }
            }
        }
    }

    /// Like `spawn`, for tasks that always produce a result.
    fn spawn_reload<F>(&self, task: F)
    where
        F: Future<Output = Loaded> + Send + 'static,
    {
        self.spawn(async move { Ok(task.await) });
    }

    fn spawn<F>(&self, task: F)
    where
        F: Future<Output = Result<Loaded, FetchError>> + Send + 'static,
    {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            match task.await {
                Ok(loaded) => {
                    let _ = tx.send(loaded);
                    ctx.request_repaint();
                }
                // A channel without emotes on a provider is normal.
                Err(FetchError::NotFound) => {}
                Err(err) => tracing::warn!(%err, "loading emotes or badges failed"),
            }
        });
    }
}

fn channel_emotes(
    channel: String,
    provider: Provider,
    emotes: Result<EmoteMap, FetchError>,
) -> Result<Loaded, FetchError> {
    emotes.map(|emotes| Loaded::ChannelEmotes {
        channel,
        provider,
        emotes,
    })
}

/// A manual reload's result and the message C++ shows for it
/// (`BttvEmotes::loadChannel` and friends with `manualRefresh`).
fn reloaded(
    channel: String,
    provider_name: &str,
    result: Result<(Loaded, bool), FetchError>,
) -> Loaded {
    let no_emotes = || format!("This channel has no {provider_name} channel emotes.");
    let (loaded, text) = match result {
        Ok((loaded, true)) => (
            Some(loaded),
            format!("{provider_name} channel emotes reloaded."),
        ),
        Ok((loaded, false)) => (Some(loaded), no_emotes()),
        Err(FetchError::NotFound) => (None, no_emotes()),
        Err(err) => (
            None,
            format!("Failed to fetch {provider_name} channel emotes. (Error: {err})"),
        ),
    };
    let notice = Loaded::Notice { channel, text };
    Loaded::Many(loaded.into_iter().chain([notice]).collect())
}

fn set(sets: &mut EmoteSets, provider: Provider, emotes: EmoteMap) {
    let emotes = Arc::new(emotes);
    match provider {
        Provider::Bttv => sets.bttv = emotes,
        Provider::Ffz => sets.ffz = emotes,
        Provider::SevenTv => sets.seventv = emotes,
        Provider::Twitch | Provider::Emoji => {}
    }
}
