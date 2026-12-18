//! A pool of WebSocket connections to a simple pub/sub server.
//!
//! Ported from `providers/liveupdates/BasicPubSubManager.hpp` and
//! `BasicPubSubClient.hpp`: each connection holds at most
//! [`Protocol::MAX_SUBSCRIPTIONS`] subscriptions; new subscriptions go to
//! the first connection with room, else wait while a new connection opens.
//! When an open connection closes, its subscriptions are resubscribed; when
//! one fails to open, they wait and a new connection is tried after an
//! exponential backoff (1, 2, 4, 8, then 16 seconds).

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

/// What a pub/sub server speaks.
pub trait Protocol: Send + 'static {
    type Subscription: Clone + Eq + Hash + Debug + Send + 'static;
    type Event: Send + 'static;
    /// Per-connection state, e.g. 7TV's heartbeat.
    type Connection: Send + 'static;

    /// Subscriptions one connection may hold (`maxSubscriptions`).
    const MAX_SUBSCRIPTIONS: usize = 100;

    fn new_connection(&self) -> Self::Connection;
    /// `onOpen`.
    fn on_open(&self, _conn: &mut Self::Connection, _now: Instant) {}
    fn encode_subscribe(&self, sub: &Self::Subscription) -> String;
    fn encode_unsubscribe(&self, sub: &Self::Subscription) -> String;
    /// `onMessage`: events to report, and whether to close the connection.
    fn on_message(
        &self,
        conn: &mut Self::Connection,
        text: &str,
        now: Instant,
    ) -> (Vec<Self::Event>, bool);
    /// Called every [`Protocol::check_interval`]; return true to close.
    fn check(&self, _conn: &Self::Connection, _now: Instant) -> bool {
        false
    }
    /// Text to send on an open connection after each [`Protocol::check`]
    /// that kept it, e.g. Twitch PubSub's `PING`.
    fn heartbeat(&self, _conn: &Self::Connection) -> Option<String> {
        None
    }
    /// How often to call [`Protocol::check`]; `None` never.
    fn check_interval(&self, _conns: &[&Self::Connection]) -> Option<Duration> {
        None
    }
}

/// `ExponentialBackoff<5>` starting at one second.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Backoff {
    step: u32,
}

impl Backoff {
    const MAX_STEPS: u32 = 5;

    pub(crate) fn next(&mut self) -> Duration {
        let step = self.step.max(1);
        let next = Duration::from_secs(1) * (1 << (step - 1));
        self.step = (step + 1).min(Self::MAX_STEPS);
        next
    }

    pub(crate) fn reset(&mut self) {
        self.step = 1;
    }
}

enum Command<S> {
    Subscribe(S),
    Unsubscribe(S),
    /// Send raw text on any open connection (BTTV `broadcast_me`).
    SendAny(String),
}

enum Internal {
    Opened(usize),
    Text(usize, String),
    Closed(usize),
    AddClient,
}

/// A handle to the pool. Dropping every handle stops it.
pub struct Pool<P: Protocol> {
    commands: mpsc::UnboundedSender<Command<P::Subscription>>,
}

impl<P: Protocol> Clone for Pool<P> {
    fn clone(&self) -> Self {
        Self {
            commands: self.commands.clone(),
        }
    }
}

impl<P: Protocol> Pool<P> {
    /// Starts the pool on the current Tokio runtime. Connections are only
    /// made once something is subscribed.
    pub fn start(url: &str, protocol: P) -> (Self, mpsc::UnboundedReceiver<P::Event>) {
        chatterino_twitch::install_crypto_provider();
        let (commands, command_rx) = mpsc::unbounded_channel();
        let (events, event_rx) = mpsc::unbounded_channel();
        let manager = Manager {
            url: url.to_owned(),
            protocol,
            clients: HashMap::new(),
            pending: Vec::new(),
            next_id: 0,
            adding_client: false,
            backoff: Backoff::default(),
            events,
        };
        tokio::spawn(manager.run(command_rx));
        (Self { commands }, event_rx)
    }

    /// `BasicPubSubManager::subscribe`.
    pub fn subscribe(&self, sub: P::Subscription) {
        let _ = self.commands.send(Command::Subscribe(sub));
    }

    /// `BasicPubSubManager::unsubscribe`.
    pub fn unsubscribe(&self, sub: P::Subscription) {
        let _ = self.commands.send(Command::Unsubscribe(sub));
    }

    /// Sends `text` on some open connection, if there is one.
    pub fn send_any(&self, text: String) {
        let _ = self.commands.send(Command::SendAny(text));
    }
}

struct Client<P: Protocol> {
    subscriptions: HashSet<P::Subscription>,
    open: bool,
    conn: P::Connection,
    outgoing: mpsc::UnboundedSender<OutMsg>,
}

enum OutMsg {
    Text(String),
    Close,
}

struct Manager<P: Protocol> {
    url: String,
    protocol: P,
    clients: HashMap<usize, Client<P>>,
    pending: Vec<P::Subscription>,
    next_id: usize,
    adding_client: bool,
    backoff: Backoff,
    events: mpsc::UnboundedSender<P::Event>,
}

impl<P: Protocol> Manager<P> {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command<P::Subscription>>) {
        let (internal_tx, mut internal) = mpsc::unbounded_channel();
        let mut next_check = None::<tokio::time::Instant>;
        loop {
            let interval = {
                let conns: Vec<_> = self.clients.values().map(|c| &c.conn).collect();
                self.protocol.check_interval(&conns)
            };
            if let Some(interval) = interval {
                next_check.get_or_insert_with(|| tokio::time::Instant::now() + interval);
            } else {
                next_check = None;
            }
            let check = async {
                match next_check {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                cmd = commands.recv() => match cmd {
                    None => break,
                    Some(Command::Subscribe(sub)) => self.subscribe(sub, &internal_tx),
                    Some(Command::Unsubscribe(sub)) => self.unsubscribe(&sub),
                    Some(Command::SendAny(text)) => {
                        if let Some(client) = self.clients.values().find(|c| c.open) {
                            let _ = client.outgoing.send(OutMsg::Text(text));
                        }
                    }
                },
                Some(msg) = internal.recv() => match msg {
                    Internal::Opened(id) => self.on_open(id, &internal_tx),
                    Internal::Closed(id) => self.on_close(id, &internal_tx),
                    Internal::AddClient => self.add_client(&internal_tx),
                    Internal::Text(id, text) => {
                        if let Some(client) = self.clients.get_mut(&id) {
                            let (events, close) =
                                self.protocol.on_message(&mut client.conn, &text, Instant::now());
                            for event in events {
                                let _ = self.events.send(event);
                            }
                            if close {
                                let _ = client.outgoing.send(OutMsg::Close);
                            }
                        }
                    }
                },
                () = check => {
                    next_check = None;
                    let now = Instant::now();
                    for client in self.clients.values() {
                        if self.protocol.check(&client.conn, now) {
                            let _ = client.outgoing.send(OutMsg::Close);
                        } else if client.open
                            && let Some(text) = self.protocol.heartbeat(&client.conn)
                        {
                            let _ = client.outgoing.send(OutMsg::Text(text));
                        }
                    }
                }
            }
        }
        for client in self.clients.values() {
            let _ = client.outgoing.send(OutMsg::Close);
        }
    }

    fn is_subscribed(&self, sub: &P::Subscription) -> bool {
        self.clients.values().any(|c| c.subscriptions.contains(sub)) || self.pending.contains(sub)
    }

    /// `BasicPubSubClient::subscribe` on one client.
    fn client_subscribe(protocol: &P, client: &mut Client<P>, sub: &P::Subscription) -> bool {
        if client.subscriptions.len() >= P::MAX_SUBSCRIPTIONS {
            return false;
        }
        if !client.subscriptions.insert(sub.clone()) {
            return true;
        }
        let _ = client
            .outgoing
            .send(OutMsg::Text(protocol.encode_subscribe(sub)));
        true
    }

    fn subscribe(&mut self, sub: P::Subscription, internal: &mpsc::UnboundedSender<Internal>) {
        if self.is_subscribed(&sub) {
            return;
        }
        // trySubscribe: any client, open or still connecting (its outgoing
        // queue is flushed once it opens).
        for client in self.clients.values_mut() {
            if Self::client_subscribe(&self.protocol, client, &sub) {
                return;
            }
        }
        self.add_client(internal);
        self.pending.push(sub);
    }

    fn unsubscribe(&mut self, sub: &P::Subscription) {
        for client in self.clients.values_mut() {
            if client.subscriptions.remove(sub) {
                let _ = client
                    .outgoing
                    .send(OutMsg::Text(self.protocol.encode_unsubscribe(sub)));
                return;
            }
        }
        self.pending.retain(|p| p != sub);
    }

    fn on_open(&mut self, id: usize, internal: &mpsc::UnboundedSender<Internal>) {
        self.adding_client = false;
        self.backoff.reset();
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        client.open = true;
        self.protocol.on_open(&mut client.conn, Instant::now());
        let mut take = self.pending.len().min(P::MAX_SUBSCRIPTIONS);
        while take > 0 {
            let Some(last) = self.pending.pop() else {
                break;
            };
            if !Self::client_subscribe(&self.protocol, client, &last) {
                self.pending.push(last);
                break;
            }
            take -= 1;
        }
        if !self.pending.is_empty() {
            self.add_client(internal);
        }
    }

    fn on_close(&mut self, id: usize, internal: &mpsc::UnboundedSender<Internal>) {
        self.adding_client = false;
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        if !client.open {
            tracing::warn!(url = self.url, "live updates connection failed to open");
            self.pending.extend(client.subscriptions);
            let delay = self.backoff.next();
            let internal = internal.clone();
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                let _ = internal.send(Internal::AddClient);
            });
            return;
        }
        tracing::debug!(
            url = self.url,
            "live updates connection closed, resubscribing"
        );
        for sub in client.subscriptions {
            self.subscribe(sub, internal);
        }
    }

    fn add_client(&mut self, internal: &mpsc::UnboundedSender<Internal>) {
        if self.adding_client {
            return;
        }
        self.adding_client = true;
        let id = self.next_id;
        self.next_id += 1;
        let (outgoing, outgoing_rx) = mpsc::unbounded_channel();
        self.clients.insert(
            id,
            Client {
                subscriptions: HashSet::new(),
                open: false,
                conn: self.protocol.new_connection(),
                outgoing,
            },
        );
        tokio::spawn(connection(
            self.url.clone(),
            id,
            outgoing_rx,
            internal.clone(),
        ));
    }
}

/// One WebSocket connection: reports open, text and close to the manager
/// and sends what it is given.
async fn connection(
    url: String,
    id: usize,
    mut outgoing: mpsc::UnboundedReceiver<OutMsg>,
    internal: mpsc::UnboundedSender<Internal>,
) {
    let ws = match tokio_tungstenite::connect_async(url.as_str()).await {
        Ok((ws, _)) => ws,
        Err(err) => {
            tracing::debug!(url, "live updates connect failed: {err}");
            let _ = internal.send(Internal::Closed(id));
            return;
        }
    };
    let _ = internal.send(Internal::Opened(id));
    let (mut sink, mut stream) = ws.split();
    loop {
        tokio::select! {
            out = outgoing.recv() => match out {
                Some(OutMsg::Text(text)) => {
                    if sink.send(WsMessage::text(text)).await.is_err() {
                        break;
                    }
                }
                Some(OutMsg::Close) | None => {
                    let _ = sink.close().await;
                    break;
                }
            },
            incoming = stream.next() => match incoming {
                Some(Ok(WsMessage::Text(text))) => {
                    let _ = internal.send(Internal::Text(id, text.to_string()));
                }
                Some(Ok(WsMessage::Binary(bytes))) => {
                    let _ = internal.send(Internal::Text(id, String::from_utf8_lossy(&bytes).into_owned()));
                }
                Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = internal.send(Internal::Closed(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_16s() {
        let mut b = Backoff::default();
        let secs: Vec<_> = (0..7).map(|_| b.next().as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 16, 16]);
        b.reset();
        assert_eq!(b.next().as_secs(), 1);
    }
}
