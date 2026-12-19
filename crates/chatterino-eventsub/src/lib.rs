//! Twitch EventSub over WebSocket.
//!
//! Ported from `providers/twitch/eventsub/Controller.cpp` (subscription
//! states, retries with a 500 ms to 16 s backoff plus jitter, resubscribing
//! after a lost connection, following `session_reconnect`),
//! `eventsub/Connection.cpp` (session ID, one Twitch user per connection)
//! and `lib/twitch-eventsub-ws` `Session` (message types, keepalive
//! timeout of twice what Twitch announces).
//!
//! Unlike C++ (one connection, see the TODO in `getViableConnection`), a
//! connection that holds Twitch's 300 subscriptions makes the next ones
//! go to a new connection, up to the 3 Twitch allows: a moderator of
//! dozens of channels needs 5 per channel.
//!
//! The caller says which subscriptions it wants with
//! [`EventSub::subscribe`] and [`EventSub::unsubscribe`]; notifications
//! arrive on the receiver returned by [`EventSub::start`].

mod protocol;

use std::collections::BTreeMap;
use std::time::Duration;

use chatterino_helix::{ErrorKind, Helix, SubscriptionRequest};
use futures_util::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as WsMessage;

pub use protocol::{Frame, Notification, parse};

/// `getEventSubHost()`.
pub const URL: &str = "wss://eventsub.wss.twitch.tv/ws";

/// Twitch's limit of enabled subscriptions on one WebSocket connection.
pub const MAX_SUBSCRIPTIONS_PER_CONNECTION: usize = 300;

/// Twitch's limit of WebSocket connections with subscriptions per user
/// (and client ID).
pub const MAX_CONNECTIONS: usize = 3;

/// `ExponentialBackoff<6>{500ms}`: 0.5, 1, 2, 4, 8, 16 s.
#[derive(Debug, Clone, Default)]
struct Backoff {
    step: u32,
}

impl Backoff {
    const STEPS: u32 = 6;

    fn next(&mut self) -> Duration {
        let delay = Duration::from_millis(500) * 2u32.pow(self.step);
        if self.step + 1 < Self::STEPS {
            self.step += 1;
        }
        delay
    }

    fn reset(&mut self) {
        self.step = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Subscribing,
    Retrying,
    Subscribed,
    Failed,
}

#[derive(Debug)]
struct Subscription {
    state: State,
    id: Option<String>,
    /// The session it is on, or being subscribed on.
    session: Option<String>,
    backoff: Backoff,
    retry_at: Option<Instant>,
}

enum Command {
    Subscribe(SubscriptionRequest),
    Unsubscribe(SubscriptionRequest),
}

enum Internal {
    Frame {
        generation: u64,
        frame: Frame,
    },
    Closed {
        generation: u64,
    },
    Subscribed {
        request: SubscriptionRequest,
        session_id: String,
        result: Result<String, chatterino_helix::Error>,
    },
}

/// A handle to the EventSub task. Cheap to clone.
#[derive(Clone)]
pub struct EventSub {
    tx: UnboundedSender<Command>,
}

impl EventSub {
    /// Starts the EventSub task. Must be called inside a tokio runtime.
    pub fn start(url: &str, helix: Helix) -> (Self, UnboundedReceiver<Notification>) {
        Self::start_with_limit(url, helix, MAX_SUBSCRIPTIONS_PER_CONNECTION)
    }

    /// [`EventSub::start`] with another limit of subscriptions per
    /// connection (for tests).
    pub fn start_with_limit(
        url: &str,
        helix: Helix,
        per_connection: usize,
    ) -> (Self, UnboundedReceiver<Notification>) {
        chatterino_twitch::install_crypto_provider();
        let (tx, rx) = unbounded_channel();
        let (out, notifications) = unbounded_channel();
        let (internal_tx, internal_rx) = unbounded_channel();
        let controller = Controller {
            url: url.to_owned(),
            helix,
            subscriptions: BTreeMap::new(),
            connections: Vec::new(),
            per_connection: per_connection.max(1),
            generation: 0,
            out,
            internal: internal_tx,
        };
        tokio::spawn(controller.run(rx, internal_rx));
        (Self { tx }, notifications)
    }

    /// `Controller::subscribe`. Subscribing twice is the same as once.
    pub fn subscribe(&self, request: SubscriptionRequest) {
        let _ = self.tx.send(Command::Subscribe(request));
    }

    /// Drops a subscription (`SubscriptionHandle` going away).
    pub fn unsubscribe(&self, request: SubscriptionRequest) {
        let _ = self.tx.send(Command::Unsubscribe(request));
    }
}

struct Connection {
    generation: u64,
    session_id: Option<String>,
    /// While a `session_reconnect` replacement waits for its welcome: the
    /// session it takes over, whose subscriptions it carries.
    pending_session: Option<String>,
    /// `Connection::twitchUserID`: whose subscriptions it carries.
    owner: Option<String>,
    keepalive: Option<Duration>,
    received: bool,
    keepalive_at: Option<Instant>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

struct Controller {
    url: String,
    helix: Helix,
    subscriptions: BTreeMap<SubscriptionRequest, Subscription>,
    /// At most [`MAX_CONNECTIONS`].
    connections: Vec<Connection>,
    per_connection: usize,
    generation: u64,
    out: UnboundedSender<Notification>,
    internal: UnboundedSender<Internal>,
}

impl Controller {
    async fn run(
        mut self,
        mut commands: UnboundedReceiver<Command>,
        mut internal: UnboundedReceiver<Internal>,
    ) {
        loop {
            let deadline = self.next_deadline();
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Command::Subscribe(request)) => self.add(request),
                    Some(Command::Unsubscribe(request)) => self.remove(&request),
                    None => return,
                },
                Some(event) = internal.recv() => self.handle(event),
                () = sleep_until(deadline) => self.on_timer(),
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let retries = self.subscriptions.values().filter_map(|s| s.retry_at);
        let keepalive = self.connections.iter().filter_map(|c| c.keepalive_at);
        retries.chain(keepalive).min()
    }

    fn add(&mut self, request: SubscriptionRequest) {
        let sub = self
            .subscriptions
            .entry(request.clone())
            .or_insert(Subscription {
                state: State::Failed,
                id: None,
                session: None,
                backoff: Backoff::default(),
                retry_at: None,
            });
        if sub.state != State::Failed {
            return;
        }
        tracing::debug!("Set state to subscribing {request}");
        sub.state = State::Subscribing;
        sub.backoff.reset();
        self.try_subscribe(&request);
    }

    /// `Controller::removeRef` with the last reference gone.
    fn remove(&mut self, request: &SubscriptionRequest) {
        let Some(sub) = self.subscriptions.remove(request) else {
            return;
        };
        // A connection without subscriptions may carry another user's.
        let empty: Vec<bool> = self
            .connections
            .iter()
            .map(|c| c.session_id.is_some() && self.count_on(c.session_id.as_deref()) == 0)
            .collect();
        for (conn, empty) in self.connections.iter_mut().zip(empty) {
            if empty {
                conn.owner = None;
            }
        }
        let Some(id) = sub.id else {
            return;
        };
        tracing::debug!("Unsubscribing from {request}");
        let helix = self.helix.clone();
        tokio::spawn(async move {
            if let Err(err) = helix.delete_eventsub_subscription(&id).await {
                tracing::warn!("An error occurred while attempting to unsubscribe: {err}");
            }
        });
    }

    /// `Controller::subscribe(request, isRetry)`.
    fn try_subscribe(&mut self, request: &SubscriptionRequest) {
        if let Some(sub) = self.subscriptions.get_mut(request) {
            sub.retry_at = None;
        }
        // `getViableConnection`, plus room for another subscription.
        let viable = self
            .connections
            .iter()
            .filter(|c| c.owner.is_none() || c.owner.as_ref() == Some(&request.owner_user_id))
            .filter_map(|c| c.session_id.clone())
            .find(|session| self.count_on(Some(session)) < self.per_connection);
        if let Some(session_id) = viable {
            tracing::debug!("Make helix request for {request}");
            if let Some(sub) = self.subscriptions.get_mut(request) {
                sub.session = Some(session_id.clone());
            }
            // The connection is this user's from now on, so another user's
            // requests go elsewhere.
            if let Some(conn) = self
                .connections
                .iter_mut()
                .find(|c| c.session_id.as_ref() == Some(&session_id))
            {
                conn.owner = Some(request.owner_user_id.clone());
            }
            let (helix, tx, request) = (self.helix.clone(), self.internal.clone(), request.clone());
            tokio::spawn(async move {
                let result = helix
                    .create_eventsub_subscription(&request, &session_id)
                    .await;
                let _ = tx.send(Internal::Subscribed {
                    request,
                    session_id,
                    result,
                });
            });
            return;
        }
        // Wait for a connection that's opening; else open one, if Twitch
        // allows another.
        let opening = self.connections.iter().any(|c| c.session_id.is_none());
        if !opening && self.connections.len() < MAX_CONNECTIONS {
            self.connect(self.url.clone(), None);
        } else if !opening {
            tracing::warn!("Every EventSub connection is full, waiting to subscribe to {request}");
        }
        self.retry(request);
    }

    /// The subscriptions on (or being subscribed on) `session`.
    fn count_on(&self, session: Option<&str>) -> usize {
        self.subscriptions
            .values()
            .filter(|s| {
                matches!(s.state, State::Subscribing | State::Subscribed)
                    && s.session.as_deref() == session
                    && session.is_some()
            })
            .count()
    }

    /// `Controller::retrySubscription`.
    fn retry(&mut self, request: &SubscriptionRequest) {
        let Some(sub) = self.subscriptions.get_mut(request) else {
            return;
        };
        sub.state = State::Retrying;
        let jitter = Duration::from_millis(fastrand::u64(..256));
        sub.retry_at = Some(Instant::now() + sub.backoff.next() + jitter);
    }

    /// Opens a connection, or replaces the one with generation `replacing`
    /// (`session_reconnect`: the subscriptions move with the session).
    fn connect(&mut self, url: String, replacing: Option<u64>) {
        self.generation += 1;
        let generation = self.generation;
        let tx = self.internal.clone();
        let reader = tokio::spawn(async move {
            match tokio_tungstenite::connect_async(url.as_str()).await {
                Ok((mut ws, _)) => {
                    while let Some(message) = ws.next().await {
                        let text = match message {
                            Ok(WsMessage::Text(text)) => text,
                            Ok(WsMessage::Close(_)) | Err(_) => break,
                            Ok(_) => continue,
                        };
                        match parse(&text) {
                            Some(frame) => {
                                if tx.send(Internal::Frame { generation, frame }).is_err() {
                                    return;
                                }
                            }
                            None => tracing::debug!("Unhandled EventSub message: {text}"),
                        }
                    }
                }
                Err(err) => tracing::warn!("Error in EventSub connection: {err}"),
            }
            let _ = tx.send(Internal::Closed { generation });
        });
        let old = replacing.and_then(|g| {
            let i = self.connections.iter().position(|c| c.generation == g)?;
            Some(self.connections.remove(i))
        });
        self.connections.push(Connection {
            generation,
            session_id: None,
            // The new welcome brings the same session ID.
            pending_session: old.as_ref().and_then(|c| c.session_id.clone()),
            owner: old.as_ref().and_then(|c| c.owner.clone()),
            keepalive: None,
            received: false,
            keepalive_at: None,
            reader,
        });
    }

    fn handle(&mut self, event: Internal) {
        match event {
            Internal::Frame { generation, frame } => {
                let Some(conn) = self
                    .connections
                    .iter_mut()
                    .find(|c| c.generation == generation)
                else {
                    return;
                };
                conn.received = true;
                match frame {
                    Frame::Welcome {
                        session_id,
                        keepalive_seconds,
                    } => {
                        tracing::debug!("On session welcome: {session_id}");
                        let moved = conn.pending_session.take().filter(|old| *old != session_id);
                        conn.session_id = Some(session_id);
                        // We're graceful with the keepalive timeout.
                        let keepalive = Duration::from_secs(keepalive_seconds.unwrap_or(60) * 2);
                        conn.keepalive = (!keepalive.is_zero()).then_some(keepalive);
                        conn.received = false;
                        conn.keepalive_at = conn.keepalive.map(|k| Instant::now() + k);
                        // A reconnect that came back with another session
                        // lost the old one's subscriptions.
                        if let Some(old) = moved {
                            self.resubscribe_session(&old);
                        }
                    }
                    Frame::Keepalive | Frame::Revocation { .. } => {}
                    Frame::Reconnect { url } => {
                        // Subscriptions move with the session to the new URL.
                        if let Some(url) = url {
                            tracing::debug!("Using reconnect URL to reconnect");
                            self.connect(url, Some(generation));
                        } else {
                            self.lost_connection(generation);
                        }
                    }
                    Frame::Notification(notification) => {
                        let _ = self.out.send(notification);
                    }
                }
            }
            Internal::Closed { generation } => {
                if self.connections.iter().any(|c| c.generation == generation) {
                    self.lost_connection(generation);
                }
            }
            Internal::Subscribed {
                request,
                session_id,
                result,
            } => self.on_subscribe_result(request, &session_id, result),
        }
    }

    /// `Controller::reconnectConnection` without a URL: subscribe again to
    /// what the connection carried.
    fn lost_connection(&mut self, generation: u64) {
        tracing::debug!("Resubscribing to topics after connection failure");
        let Some(i) = self
            .connections
            .iter()
            .position(|c| c.generation == generation)
        else {
            return;
        };
        let lost = self.connections.remove(i);
        // Waiting subscriptions keep their own retry timers: a connection
        // that never got a session doesn't reconnect at once.
        if let Some(session) = lost
            .session_id
            .clone()
            .or_else(|| lost.pending_session.clone())
        {
            self.resubscribe_session(&session);
        }
    }

    /// Subscribes again to what was on `session`.
    fn resubscribe_session(&mut self, session: &str) {
        let requests: Vec<_> = self
            .subscriptions
            .iter()
            .filter(|(_, s)| s.state != State::Failed && s.session.as_deref() == Some(session))
            .map(|(r, _)| r.clone())
            .collect();
        for request in &requests {
            if let Some(sub) = self.subscriptions.get_mut(request) {
                sub.id = None;
                sub.session = None;
                sub.backoff.reset();
                sub.state = State::Subscribing;
            }
            self.try_subscribe(request);
        }
    }

    fn on_subscribe_result(
        &mut self,
        request: SubscriptionRequest,
        session_id: &str,
        result: Result<String, chatterino_helix::Error>,
    ) {
        let live = self.connections.iter().any(|c| {
            c.session_id.as_deref() == Some(session_id)
                || c.pending_session.as_deref() == Some(session_id)
        });
        let Some(sub) = self.subscriptions.get_mut(&request) else {
            // Unsubscribed while subscribing.
            if let Ok(id) = result {
                let helix = self.helix.clone();
                tokio::spawn(async move {
                    let _ = helix.delete_eventsub_subscription(&id).await;
                });
            }
            return;
        };
        if !live || sub.session.as_deref() != Some(session_id) {
            // We disconnected meanwhile and resubscribing is underway (or
            // done): this answer is stale.
            if let Ok(id) = result {
                let helix = self.helix.clone();
                tokio::spawn(async move {
                    let _ = helix.delete_eventsub_subscription(&id).await;
                });
            }
            return;
        }
        match result {
            Ok(id) => {
                tracing::debug!("Subscription success {request}");
                sub.id = Some(id);
                sub.state = State::Subscribed;
                sub.backoff.reset();
                if let Some(conn) = self
                    .connections
                    .iter_mut()
                    .find(|c| c.session_id.as_deref() == Some(session_id))
                {
                    conn.owner = Some(request.owner_user_id.clone());
                }
            }
            Err(err) => {
                let retry = match err.kind {
                    ErrorKind::NoSession => {
                        tracing::debug!("Session expired, retrying {err} {request}");
                        true
                    }
                    ErrorKind::BadRequest
                    | ErrorKind::UserNotAuthorized
                    | ErrorKind::Forbidden
                    | ErrorKind::ConflictingOperation
                    | ErrorKind::Ratelimited => {
                        tracing::debug!("{:?} {err} {request}", err.kind);
                        false
                    }
                    _ => {
                        tracing::warn!("Unhandled error, retrying subscription {err} {request}");
                        true
                    }
                };
                sub.session = None;
                if retry {
                    self.retry(&request);
                } else {
                    tracing::warn!("Request {request} marked as failed");
                    sub.state = State::Failed;
                }
            }
        }
    }

    fn on_timer(&mut self) {
        let now = Instant::now();
        // Session::checkKeepalive
        let mut timed_out = Vec::new();
        for conn in &mut self.connections {
            if conn.keepalive_at.is_some_and(|t| t <= now) {
                if conn.received {
                    conn.received = false;
                    conn.keepalive_at = conn.keepalive.map(|k| now + k);
                } else {
                    tracing::debug!("Keepalive timeout, closing");
                    timed_out.push(conn.generation);
                }
            }
        }
        for generation in timed_out {
            self.lost_connection(generation);
        }
        let due: Vec<_> = self
            .subscriptions
            .iter()
            .filter(|(_, s)| s.retry_at.is_some_and(|t| t <= now))
            .map(|(r, _)| r.clone())
            .collect();
        for request in due {
            tracing::debug!("Retry subscribe request for {request}");
            self.try_subscribe(&request);
        }
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_16s() {
        let mut b = Backoff::default();
        let steps: Vec<u64> = (0..8).map(|_| b.next().as_millis() as u64).collect();
        assert_eq!(steps, [500, 1000, 2000, 4000, 8000, 16000, 16000, 16000]);
        b.reset();
        assert_eq!(b.next(), Duration::from_millis(500));
    }
}
