//! Live notifications: what happens when a channel goes live.
//!
//! Ported from `NotificationController::notifyTwitchChannelLive`,
//! `notifyTwitchChannelOffline` and `updateFakeChannel`
//! (`controllers/notifications/NotificationController.cpp`). This decides
//! what to do (toast, sound, taskbar flash) and keeps the `/live` channel;
//! the app does the doing.

use std::collections::HashMap;
use std::sync::Arc;

use chatterino_helix::Stream;

use crate::live::formatted_name;
use crate::{Channel, Message};

/// A channel went live (`NotificationPayload`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePayload {
    pub channel_id: String,
    pub stream_id: String,
    pub channel_name: String,
    pub display_name: String,
    pub title: String,
    /// The first live check after start up or after joining.
    pub is_initial_update: bool,
}

/// The settings a notification looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotifyOptions {
    /// The channels to notify for (`/notifications/twitch`).
    pub channels: Vec<String>,
    /// `suppressInitialLiveNotification`.
    pub suppress_initial: bool,
    /// Streamer mode with `streamerModeSuppressLiveNotifications`.
    pub suppress_all: bool,
    /// `notificationToast`.
    pub toast: bool,
    /// `notificationPlaySound`.
    pub play_sound: bool,
    /// `notificationFlashTaskbar`.
    pub flash_taskbar: bool,
    /// `notificationOnAnyChannel`.
    pub on_any_channel: bool,
}

impl NotifyOptions {
    /// `isChannelNotified`.
    pub fn is_notified(&self, channel: &str) -> bool {
        self.channels
            .iter()
            .any(|c| c.eq_ignore_ascii_case(channel))
    }
}

/// What the app should do for a notification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Show a toast (`Toasts::sendChannelNotification`).
    pub toast: bool,
    /// Play the notification sound (`NotificationController::playSound`).
    pub sound: bool,
    /// Flash the taskbar (`WindowManager::sendAlert`).
    pub flash: bool,
}

/// A channel that isn't open, whose live status is polled
/// (`FakeChannel`).
#[derive(Debug, Clone, Default)]
struct FakeChannel {
    id: String,
    live: bool,
}

/// `NotificationController`'s state.
#[derive(Debug, Default)]
pub struct Notifications {
    /// The stream last notified about, by channel ID.
    last_notified_stream_ids: HashMap<String, String>,
    /// Channels that aren't open, by lowercase name.
    fake_channels: HashMap<String, FakeChannel>,
}

/// How many messages `notifyTwitchChannelOffline` looks through.
const OFFLINE_SNAPSHOT: usize = 200;

impl Notifications {
    /// `notifyTwitchChannelLive`; `live_channel` is `/live`.
    pub fn channel_live(
        &mut self,
        live_channel: &mut Channel,
        payload: &LivePayload,
        options: &NotifyOptions,
    ) -> Outcome {
        match self.last_notified_stream_ids.get(&payload.channel_id) {
            Some(id) if *id == payload.stream_id => return Outcome::default(),
            Some(_) => self.channel_offline(live_channel, &payload.channel_id),
            None => {}
        }
        self.last_notified_stream_ids
            .insert(payload.channel_id.clone(), payload.stream_id.clone());

        let show =
            !(options.suppress_initial && payload.is_initial_update) && !options.suppress_all;
        let mut outcome = Outcome::default();
        if show && options.is_notified(&payload.channel_name) {
            outcome.toast = options.toast;
            outcome.sound = options.play_sound;
            outcome.flash = options.flash_taskbar;
        }

        // Message in /live.
        let name = formatted_name(&payload.channel_name, &payload.display_name);
        let text = crate::live::live_message_text(&name, &payload.title);
        let mut message = Message::system(&text);
        message.id = Some(payload.channel_id.as_str().into());
        // makeLiveMessage: the /live line notifies.
        message.no_notification = false;
        live_channel.push(message);

        // Notify on all channels with a ping sound.
        if show && !outcome.sound && options.on_any_channel {
            outcome.sound = true;
        }
        outcome
    }

    /// `notifyTwitchChannelOffline`: greys out the channel's "is live"
    /// line in `/live`.
    pub fn channel_offline(&self, live_channel: &mut Channel, channel_id: &str) {
        let found = live_channel
            .messages
            .iter()
            .rposition(|m| m.has_id(channel_id));
        if let Some(index) = found
            && live_channel.messages.len() - index <= OFFLINE_SNAPSHOT
        {
            live_channel.update_message(index, |m| m.disabled = true);
        }
    }

    /// `fetchFakeChannels`: which of the notified channels to ask Twitch
    /// about, given whether each is open. Open channels report their own
    /// status.
    pub fn channels_to_poll(
        &mut self,
        options: &NotifyOptions,
        is_open: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let mut poll = Vec::new();
        for name in &options.channels {
            if is_open(name) {
                self.fake_channels.remove(name);
            } else {
                poll.push(name.clone());
            }
        }
        poll
    }

    /// `updateFakeChannel`: `stream` is `Some` while `name` is live.
    pub fn update_fake_channel(
        &mut self,
        live_channel: &mut Channel,
        name: &str,
        stream: Option<&Stream>,
        options: &NotifyOptions,
    ) -> Outcome {
        let live = stream.is_some();
        let key = name.to_lowercase();
        let initial = !self.fake_channels.contains_key(&key);
        let fake = self
            .fake_channels
            .entry(key)
            .or_insert_with(|| FakeChannel {
                id: String::new(),
                live,
            });
        if fake.live == live && !initial {
            return Outcome::default(); // Nothing changed.
        }
        if let Some(stream) = stream
            && fake.id.is_empty()
        {
            fake.id.clone_from(&stream.user_id);
        }
        fake.live = live;
        let id = fake.id.clone();

        let Some(stream) = stream else {
            self.channel_offline(live_channel, &id);
            return Outcome::default();
        };
        self.channel_live(
            live_channel,
            &LivePayload {
                channel_id: stream.user_id.clone(),
                stream_id: stream.id.clone(),
                channel_name: name.to_owned(),
                display_name: stream.user_name.clone(),
                title: stream.title.clone(),
                is_initial_update: initial,
            },
            options,
        )
    }
}

impl Channel {
    /// Changes the message at `index`, so views lay it out again.
    pub(crate) fn update_message(&mut self, index: usize, change: impl FnOnce(&mut Message)) {
        if let Some(msg) = self.messages.get_mut(index) {
            change(Arc::make_mut(msg));
            self.structure_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LIVE_CHANNEL;

    fn payload(stream_id: &str, initial: bool) -> LivePayload {
        LivePayload {
            channel_id: "1".into(),
            stream_id: stream_id.into(),
            channel_name: "pajlada".into(),
            display_name: "Pajlada".into(),
            title: "hi".into(),
            is_initial_update: initial,
        }
    }

    fn options() -> NotifyOptions {
        NotifyOptions {
            channels: vec!["PAJLADA".into()],
            toast: true,
            play_sound: true,
            flash_taskbar: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_new_stream_notifies_once_and_greys_out_the_old_line() {
        let mut n = Notifications::default();
        let mut live = Channel::new(LIVE_CHANNEL);
        let first = n.channel_live(&mut live, &payload("a", false), &options());
        assert_eq!(
            first,
            Outcome {
                toast: true,
                sound: true,
                flash: true
            }
        );
        assert_eq!(&*live.messages[0].text, "Pajlada is live!");
        // The same stream again: nothing.
        assert_eq!(
            n.channel_live(&mut live, &payload("a", false), &options()),
            Outcome::default()
        );
        assert_eq!(live.messages.len(), 1);
        // A new stream of the channel: the old line is greyed out.
        n.channel_live(&mut live, &payload("b", false), &options());
        assert_eq!(live.messages.len(), 2);
        assert!(live.messages[0].disabled);
        assert!(!live.messages[1].disabled);
    }

    #[test]
    fn settings_decide_what_is_done() {
        let mut live = Channel::new(LIVE_CHANNEL);
        // Initial updates can be suppressed; the line still goes to /live.
        let mut o = options();
        o.suppress_initial = true;
        let mut n = Notifications::default();
        assert_eq!(
            n.channel_live(&mut live, &payload("a", true), &o),
            Outcome::default()
        );
        assert_eq!(live.messages.len(), 1);
        // A channel that isn't on the list only plays the "any channel" ping.
        let mut o = options();
        o.channels.clear();
        let mut n = Notifications::default();
        assert_eq!(
            n.channel_live(&mut live, &payload("a", false), &o),
            Outcome::default()
        );
        o.on_any_channel = true;
        let mut n = Notifications::default();
        assert_eq!(
            n.channel_live(&mut live, &payload("a", false), &o),
            Outcome {
                sound: true,
                ..Default::default()
            }
        );
        // Streamer mode silences everything.
        o.suppress_all = true;
        let mut n = Notifications::default();
        assert_eq!(
            n.channel_live(&mut live, &payload("a", false), &o),
            Outcome::default()
        );
    }

    #[test]
    fn closed_channels_are_polled_and_notify_on_changes() {
        let mut n = Notifications::default();
        let mut live = Channel::new(LIVE_CHANNEL);
        let o = options();
        assert_eq!(n.channels_to_poll(&o, |_| false), ["PAJLADA"]);
        assert!(n.channels_to_poll(&o, |_| true).is_empty());
        let stream = Stream {
            id: "s1".into(),
            user_id: "1".into(),
            user_name: "Pajlada".into(),
            ..Default::default()
        };
        // First answer: the channel is live, and it is the initial update.
        let first = n.update_fake_channel(&mut live, "PAJLADA", Some(&stream), &o);
        assert!(first.toast);
        // Still live: nothing. Offline: the line is greyed out.
        let again = n.update_fake_channel(&mut live, "PAJLADA", Some(&stream), &o);
        assert_eq!(again, Outcome::default());
        n.update_fake_channel(&mut live, "PAJLADA", None, &o);
        assert!(live.messages[0].disabled);
    }
}
