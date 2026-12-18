//! The 7TV event API (`wss://events.7tv.io/v3`).
//!
//! Ported from `providers/seventv/SeventvEventAPI.cpp` and
//! `eventapi/Client.cpp`, `Dispatch.cpp`, `Message.cpp`, `Subscription.cpp`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::pool::{Pool, Protocol};

/// `SEVENTV_EVENTAPI_URL`.
pub const URL: &str = "wss://events.7tv.io/v3";

/// The heartbeat interval until the server's hello says otherwise.
pub const DEFAULT_HEARTBEAT_INTERVAL: Duration = Duration::from_millis(25_000);

/// `SubscriptionType`, with its wire names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubscriptionType {
    /// `emote_set.*`, for a channel: personal emote sets of its chatters.
    AnyEmoteSet,
    CreateEmoteSet,
    UpdateEmoteSet,
    UpdateUser,
    CreateCosmetic,
    CreateEntitlement,
    DeleteEntitlement,
    ResetEntitlement,
}

impl SubscriptionType {
    pub fn name(self) -> &'static str {
        match self {
            Self::AnyEmoteSet => "emote_set.*",
            Self::CreateEmoteSet => "emote_set.create",
            Self::UpdateEmoteSet => "emote_set.update",
            Self::UpdateUser => "user.update",
            Self::CreateCosmetic => "cosmetic.create",
            Self::CreateEntitlement => "entitlement.create",
            Self::DeleteEntitlement => "entitlement.delete",
            Self::ResetEntitlement => "entitlement.reset",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [
            Self::CreateEmoteSet,
            Self::UpdateEmoteSet,
            Self::UpdateUser,
            Self::CreateCosmetic,
            Self::CreateEntitlement,
            Self::DeleteEntitlement,
            Self::ResetEntitlement,
        ]
        .into_iter()
        .find(|t| t.name() == name)
    }
}

/// `ObjectIDCondition` or `ChannelCondition`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Condition {
    ObjectId(String),
    Channel { twitch_id: String },
}

impl Condition {
    fn encode(&self) -> Value {
        match self {
            Self::ObjectId(id) => json!({ "object_id": id }),
            Self::Channel { twitch_id } => {
                json!({ "ctx": "channel", "platform": "TWITCH", "id": twitch_id })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Subscription {
    pub condition: Condition,
    pub kind: SubscriptionType,
}

/// `Opcode`.
mod op {
    pub const DISPATCH: i64 = 0;
    pub const HELLO: i64 = 1;
    pub const HEARTBEAT: i64 = 2;
    pub const RECONNECT: i64 = 4;
    pub const SUBSCRIBE: i64 = 35;
    pub const UNSUBSCRIBE: i64 = 36;
}

impl Subscription {
    fn encode(&self, opcode: i64) -> String {
        json!({
            "op": opcode,
            "d": { "type": self.kind.name(), "condition": self.condition.encode() },
        })
        .to_string()
    }
}

/// `CosmeticKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CosmeticKind {
    Badge,
    Paint,
    EmoteSet,
}

impl CosmeticKind {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "BADGE" => Some(Self::Badge),
            "PAINT" => Some(Self::Paint),
            "EMOTE_SET" => Some(Self::EmoteSet),
            _ => None,
        }
    }
}

/// What the event API tells us (the validated dispatches).
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// `EmoteAddDispatch`: `emote` is the active emote JSON.
    EmoteAdded {
        emote_set_id: String,
        actor_name: String,
        emote: Value,
    },
    /// `EmoteUpdateDispatch`: a rename.
    EmoteUpdated {
        emote_set_id: String,
        actor_name: String,
        emote_id: String,
        old_emote_name: String,
        emote_name: String,
    },
    /// `EmoteRemoveDispatch`.
    EmoteRemoved {
        emote_set_id: String,
        actor_name: String,
        emote_id: String,
        emote_name: String,
    },
    /// `UserConnectionUpdateDispatch`: a channel switched emote sets.
    UserConnectionUpdated {
        user_id: String,
        actor_name: String,
        old_emote_set_id: String,
        emote_set_id: String,
        connection_index: usize,
    },
    /// Sent after the emote events of one `emote_set.update`, to flush a
    /// personal set that was assigned while still empty.
    EmoteSetUpdated { emote_set_id: String },
    /// `EmoteSetCreateDispatch`: only personal or commercial sets matter.
    EmoteSetCreated {
        emote_set_id: String,
        personal_or_commercial: bool,
    },
    /// `CosmeticCreateDispatch`.
    CosmeticCreated { kind: CosmeticKind, data: Value },
    /// `EntitlementCreateDeleteDispatch` for `entitlement.create`.
    EntitlementCreated {
        kind: CosmeticKind,
        ref_id: String,
        user_id: String,
        user_name: String,
    },
    /// The same for `entitlement.delete`.
    EntitlementDeleted {
        kind: CosmeticKind,
        ref_id: String,
        user_id: String,
        user_name: String,
    },
}

/// Per-connection heartbeat state (`Client`).
#[derive(Debug, Clone, Copy)]
pub struct Heartbeat {
    last: Instant,
    interval: Duration,
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn array<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter())
        .into_iter()
        .flatten()
}

/// `Client::handleDispatch`: the events in one dispatch's `d`.
pub fn parse_dispatch(d: &Value) -> Vec<Event> {
    let Some(kind) = SubscriptionType::from_name(s(d, "type")) else {
        return Vec::new();
    };
    let body = d.get("body").cloned().unwrap_or(Value::Null);
    let id = s(&body, "id").to_owned();
    let actor_name = body
        .get("actor")
        .map(|a| s(a, "display_name"))
        .unwrap_or_default()
        .to_owned();
    let mut events = Vec::new();
    match kind {
        SubscriptionType::UpdateEmoteSet => {
            // onEmoteSetUpdate
            for pushed in array(&body, "pushed").filter(|p| s(p, "key") == "emotes") {
                let emote = pushed.get("value").cloned().unwrap_or(Value::Null);
                // EmoteAddDispatch::validate
                let data = emote.get("data");
                let valid = !id.is_empty()
                    && emote.as_object().is_some_and(|o| !o.is_empty())
                    && emote.get("id").is_some()
                    && emote.get("name").is_some()
                    && data.is_some_and(|d| {
                        d.get("name").is_some()
                            && d.get("host").is_some()
                            && d.get("owner").is_some()
                    });
                if valid {
                    events.push(Event::EmoteAdded {
                        emote_set_id: id.clone(),
                        actor_name: actor_name.clone(),
                        emote,
                    });
                }
            }
            for updated in array(&body, "updated").filter(|u| s(u, "key") == "emotes") {
                let old = updated.get("old_value").unwrap_or(&Value::Null);
                let new = updated.get("value").unwrap_or(&Value::Null);
                let (emote_id, old_name, name) = (s(new, "id"), s(old, "name"), s(new, "name"));
                if !id.is_empty()
                    && !emote_id.is_empty()
                    && !old_name.is_empty()
                    && !name.is_empty()
                    && old_name != name
                {
                    events.push(Event::EmoteUpdated {
                        emote_set_id: id.clone(),
                        actor_name: actor_name.clone(),
                        emote_id: emote_id.to_owned(),
                        old_emote_name: old_name.to_owned(),
                        emote_name: name.to_owned(),
                    });
                }
            }
            for pulled in array(&body, "pulled").filter(|p| s(p, "key") == "emotes") {
                let old = pulled.get("old_value").unwrap_or(&Value::Null);
                let (emote_id, name) = (s(old, "id"), s(old, "name"));
                if !id.is_empty() && !emote_id.is_empty() && !name.is_empty() {
                    events.push(Event::EmoteRemoved {
                        emote_set_id: id.clone(),
                        actor_name: actor_name.clone(),
                        emote_id: emote_id.to_owned(),
                        emote_name: name.to_owned(),
                    });
                }
            }
            if !id.is_empty() {
                events.push(Event::EmoteSetUpdated { emote_set_id: id });
            }
        }
        SubscriptionType::UpdateUser => {
            // onUserUpdate
            for updated in array(&body, "updated").filter(|u| s(u, "key") == "connections") {
                let index = updated
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|i| usize::try_from(i).ok())
                    .unwrap_or(0);
                for value in array(updated, "value").filter(|v| s(v, "key") == "emote_set") {
                    let old = value
                        .get("old_value")
                        .map(|o| s(o, "id"))
                        .unwrap_or_default();
                    let new = value.get("value").map(|o| s(o, "id")).unwrap_or_default();
                    if !id.is_empty() && !old.is_empty() && !new.is_empty() {
                        events.push(Event::UserConnectionUpdated {
                            user_id: id.clone(),
                            actor_name: actor_name.clone(),
                            old_emote_set_id: old.to_owned(),
                            emote_set_id: new.to_owned(),
                            connection_index: index,
                        });
                    }
                }
            }
        }
        SubscriptionType::CreateCosmetic => {
            let object = body.get("object").unwrap_or(&Value::Null);
            let data = object.get("data").cloned().unwrap_or(Value::Null);
            if let Some(kind) = CosmeticKind::parse(s(object, "kind"))
                && data.as_object().is_some_and(|o| !o.is_empty())
            {
                events.push(Event::CosmeticCreated { kind, data });
            }
        }
        SubscriptionType::CreateEntitlement | SubscriptionType::DeleteEntitlement => {
            let object = body.get("object").unwrap_or(&Value::Null);
            let ref_id = s(object, "ref_id").to_owned();
            let twitch = object
                .get("user")
                .map(|u| array(u, "connections").find(|c| s(c, "platform") == "TWITCH"))
                .unwrap_or_default();
            let (user_id, user_name) = twitch
                .map(|c| (s(c, "id").to_owned(), s(c, "username").to_owned()))
                .unwrap_or_default();
            if let Some(cosmetic) = CosmeticKind::parse(s(object, "kind"))
                && !user_id.is_empty()
                && !user_name.is_empty()
                && !ref_id.is_empty()
            {
                events.push(if kind == SubscriptionType::CreateEntitlement {
                    Event::EntitlementCreated {
                        kind: cosmetic,
                        ref_id,
                        user_id,
                        user_name,
                    }
                } else {
                    Event::EntitlementDeleted {
                        kind: cosmetic,
                        ref_id,
                        user_id,
                        user_name,
                    }
                });
            }
        }
        SubscriptionType::CreateEmoteSet => {
            // onEmoteSetCreate: Personal (1 << 2) or Commercial (1 << 3).
            let object = body.get("object").unwrap_or(&Value::Null);
            let emote_set_id = s(object, "id");
            let flags = object.get("flags").and_then(Value::as_i64).unwrap_or(0);
            if !emote_set_id.is_empty() {
                events.push(Event::EmoteSetCreated {
                    emote_set_id: emote_set_id.to_owned(),
                    personal_or_commercial: flags & (1 << 2 | 1 << 3) != 0,
                });
            }
        }
        // Unhandled in C++ too; never dispatched under its own name.
        SubscriptionType::ResetEntitlement | SubscriptionType::AnyEmoteSet => {}
    }
    events
}

pub struct Seventv;

impl Protocol for Seventv {
    type Subscription = Subscription;
    type Event = Event;
    type Connection = Heartbeat;

    fn new_connection(&self) -> Heartbeat {
        Heartbeat {
            last: Instant::now(),
            interval: DEFAULT_HEARTBEAT_INTERVAL,
        }
    }

    fn on_open(&self, conn: &mut Heartbeat, now: Instant) {
        conn.last = now;
    }

    fn encode_subscribe(&self, sub: &Subscription) -> String {
        sub.encode(op::SUBSCRIBE)
    }

    fn encode_unsubscribe(&self, sub: &Subscription) -> String {
        sub.encode(op::UNSUBSCRIBE)
    }

    /// `Client::onMessage`.
    fn on_message(&self, conn: &mut Heartbeat, text: &str, now: Instant) -> (Vec<Event>, bool) {
        let Ok(json) = serde_json::from_str::<Value>(text) else {
            return (Vec::new(), false);
        };
        let d = json.get("d").cloned().unwrap_or(Value::Null);
        match json.get("op").and_then(Value::as_i64).unwrap_or(-1) {
            op::HELLO => {
                let ms = d
                    .get("heartbeat_interval")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                conn.interval = Duration::from_millis(ms);
                (Vec::new(), false)
            }
            op::HEARTBEAT => {
                conn.last = now;
                (Vec::new(), false)
            }
            op::DISPATCH => (parse_dispatch(&d), false),
            op::RECONNECT => (Vec::new(), true),
            _ => (Vec::new(), false),
        }
    }

    /// `Client::checkHeartbeat`: close after three missed heartbeats.
    fn check(&self, conn: &Heartbeat, now: Instant) -> bool {
        now.duration_since(conn.last) > conn.interval * 3
    }

    /// `checkHeartbeats` runs at the smallest interval of any connection.
    fn check_interval(&self, conns: &[&Heartbeat]) -> Option<Duration> {
        if conns.is_empty() {
            return None;
        }
        Some(
            conns
                .iter()
                .map(|c| c.interval)
                .min()
                .unwrap_or(DEFAULT_HEARTBEAT_INTERVAL)
                .max(Duration::from_millis(100)),
        )
    }
}

#[derive(Default)]
struct Subscribed {
    emote_sets: HashSet<String>,
    users: HashSet<String>,
    twitch_channels: HashSet<String>,
}

/// `SeventvEventAPI`.
#[derive(Clone)]
pub struct SeventvEventApi {
    pool: Pool<Seventv>,
    subscribed: Arc<Mutex<Subscribed>>,
}

const CHANNEL_TYPES: [SubscriptionType; 4] = [
    SubscriptionType::CreateCosmetic,
    SubscriptionType::CreateEntitlement,
    SubscriptionType::DeleteEntitlement,
    SubscriptionType::AnyEmoteSet,
];

impl SeventvEventApi {
    pub fn start(url: &str) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (pool, events) = Pool::start(url, Seventv);
        (
            Self {
                pool,
                subscribed: Arc::default(),
            },
            events,
        )
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Subscribed> {
        self.subscribed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `subscribeUser`: a 7TV user (set switches) and their emote set.
    pub fn subscribe_user(&self, user_id: &str, emote_set_id: &str) {
        let (new_user, new_set) = {
            let mut subs = self.lock();
            (
                !user_id.is_empty() && subs.users.insert(user_id.to_owned()),
                !emote_set_id.is_empty() && subs.emote_sets.insert(emote_set_id.to_owned()),
            )
        };
        if new_user {
            self.pool.subscribe(Subscription {
                condition: Condition::ObjectId(user_id.to_owned()),
                kind: SubscriptionType::UpdateUser,
            });
        }
        if new_set {
            self.pool.subscribe(Subscription {
                condition: Condition::ObjectId(emote_set_id.to_owned()),
                kind: SubscriptionType::UpdateEmoteSet,
            });
        }
    }

    /// `subscribeTwitchChannel`: badges and paints of its chatters.
    pub fn subscribe_twitch_channel(&self, twitch_id: &str) {
        if self.lock().twitch_channels.insert(twitch_id.to_owned()) {
            for kind in CHANNEL_TYPES {
                self.pool.subscribe(Subscription {
                    condition: Condition::Channel {
                        twitch_id: twitch_id.to_owned(),
                    },
                    kind,
                });
            }
        }
    }

    pub fn unsubscribe_emote_set(&self, id: &str) {
        if self.lock().emote_sets.remove(id) {
            self.pool.unsubscribe(Subscription {
                condition: Condition::ObjectId(id.to_owned()),
                kind: SubscriptionType::UpdateEmoteSet,
            });
        }
    }

    pub fn unsubscribe_user(&self, id: &str) {
        if self.lock().users.remove(id) {
            self.pool.unsubscribe(Subscription {
                condition: Condition::ObjectId(id.to_owned()),
                kind: SubscriptionType::UpdateUser,
            });
        }
    }

    pub fn unsubscribe_twitch_channel(&self, twitch_id: &str) {
        if self.lock().twitch_channels.remove(twitch_id) {
            for kind in CHANNEL_TYPES {
                self.pool.unsubscribe(Subscription {
                    condition: Condition::Channel {
                        twitch_id: twitch_id.to_owned(),
                    },
                    kind,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_subscriptions() {
        let sub = Subscription {
            condition: Condition::ObjectId("set1".into()),
            kind: SubscriptionType::UpdateEmoteSet,
        };
        let v: Value = serde_json::from_str(&sub.encode(op::SUBSCRIBE)).unwrap();
        assert_eq!(
            v,
            json!({"op": 35, "d": {"type": "emote_set.update", "condition": {"object_id": "set1"}}})
        );
        let chan = Subscription {
            condition: Condition::Channel {
                twitch_id: "11".into(),
            },
            kind: SubscriptionType::CreateCosmetic,
        };
        let v: Value = serde_json::from_str(&chan.encode(op::UNSUBSCRIBE)).unwrap();
        assert_eq!(
            v,
            json!({"op": 36, "d": {"type": "cosmetic.create", "condition": {"ctx": "channel", "platform": "TWITCH", "id": "11"}}})
        );
    }

    #[test]
    fn parses_emote_set_updates() {
        let d = json!({
            "type": "emote_set.update",
            "body": {
                "id": "set1",
                "actor": {"display_name": "Mod"},
                "pushed": [
                    {"key": "emotes", "value": {"id": "e1", "name": "a", "data": {"name": "a", "host": {}, "owner": {}}}},
                    {"key": "emotes", "value": {"id": "e2", "name": "bad"}},
                    {"key": "other", "value": {}}
                ],
                "updated": [
                    {"key": "emotes", "old_value": {"name": "old"}, "value": {"id": "e3", "name": "new"}},
                    {"key": "emotes", "old_value": {"name": "same"}, "value": {"id": "e4", "name": "same"}}
                ],
                "pulled": [{"key": "emotes", "old_value": {"id": "e5", "name": "gone"}}]
            }
        });
        let events = parse_dispatch(&d);
        assert_eq!(events.len(), 4, "{events:?}");
        assert!(matches!(&events[0], Event::EmoteAdded { actor_name, .. } if actor_name == "Mod"));
        assert_eq!(
            events[1],
            Event::EmoteUpdated {
                emote_set_id: "set1".into(),
                actor_name: "Mod".into(),
                emote_id: "e3".into(),
                old_emote_name: "old".into(),
                emote_name: "new".into()
            }
        );
        assert!(
            matches!(&events[2], Event::EmoteRemoved { emote_name, .. } if emote_name == "gone")
        );
        assert_eq!(
            events[3],
            Event::EmoteSetUpdated {
                emote_set_id: "set1".into()
            }
        );
    }

    #[test]
    fn parses_emote_set_creation() {
        let create = |flags: i64| {
            parse_dispatch(&json!({"type": "emote_set.create",
                "body": {"id": "x", "object": {"id": "p1", "flags": flags}}}))
        };
        assert_eq!(
            create(4),
            [Event::EmoteSetCreated {
                emote_set_id: "p1".into(),
                personal_or_commercial: true
            }]
        );
        assert!(matches!(
            create(1)[..],
            [Event::EmoteSetCreated {
                personal_or_commercial: false,
                ..
            }]
        ));
        assert_eq!(SubscriptionType::AnyEmoteSet.name(), "emote_set.*");
    }

    #[test]
    fn parses_user_and_entitlement_dispatches() {
        let user = json!({"type": "user.update", "body": {"id": "u1", "actor": {"display_name": "Streamer"},
            "updated": [{"key": "connections", "index": 2, "value": [
                {"key": "emote_set", "old_value": {"id": "s1"}, "value": {"id": "s2"}}]}]}});
        assert_eq!(
            parse_dispatch(&user),
            [Event::UserConnectionUpdated {
                user_id: "u1".into(),
                actor_name: "Streamer".into(),
                old_emote_set_id: "s1".into(),
                emote_set_id: "s2".into(),
                connection_index: 2
            }]
        );
        let ent = json!({"type": "entitlement.create", "body": {"object": {"kind": "BADGE", "ref_id": "b1",
            "user": {"connections": [{"platform": "YOUTUBE", "id": "y"}, {"platform": "TWITCH", "id": "t1", "username": "name"}]}}}});
        assert_eq!(
            parse_dispatch(&ent),
            [Event::EntitlementCreated {
                kind: CosmeticKind::Badge,
                ref_id: "b1".into(),
                user_id: "t1".into(),
                user_name: "name".into()
            }]
        );
        let cosmetic = json!({"type": "cosmetic.create", "body": {"object": {"kind": "PAINT", "data": {"id": "p"}}}});
        assert!(matches!(
            parse_dispatch(&cosmetic)[..],
            [Event::CosmeticCreated {
                kind: CosmeticKind::Paint,
                ..
            }]
        ));
        assert!(parse_dispatch(&json!({"type": "entitlement.reset"})).is_empty());
    }

    #[test]
    fn heartbeats_and_reconnects() {
        let p = Seventv;
        let t0 = Instant::now();
        let mut conn = p.new_connection();
        p.on_open(&mut conn, t0);
        p.on_message(&mut conn, r#"{"op":1,"d":{"heartbeat_interval":1000}}"#, t0);
        assert_eq!(p.check_interval(&[&conn]), Some(Duration::from_secs(1)));
        assert!(!p.check(&conn, t0 + Duration::from_millis(2900)));
        assert!(p.check(&conn, t0 + Duration::from_millis(3100)));
        p.on_message(&mut conn, r#"{"op":2,"d":{}}"#, t0 + Duration::from_secs(3));
        assert!(!p.check(&conn, t0 + Duration::from_millis(3100)));
        assert!(
            p.on_message(&mut conn, r#"{"op":4,"d":{}}"#, t0).1,
            "reconnect closes"
        );
    }
}
