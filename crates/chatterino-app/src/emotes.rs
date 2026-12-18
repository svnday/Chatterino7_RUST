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
}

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
            }
        }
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

fn set(sets: &mut EmoteSets, provider: Provider, emotes: EmoteMap) {
    let emotes = Arc::new(emotes);
    match provider {
        Provider::Bttv => sets.bttv = emotes,
        Provider::Ffz => sets.ffz = emotes,
        Provider::SevenTv => sets.seventv = emotes,
        Provider::Twitch | Provider::Emoji => {}
    }
}
