//! A Twitch IRC client over WebSocket that keeps itself connected.
//!
//! The client runs as a tokio task. You talk to it through a cloneable
//! [`TwitchClient`] handle and receive [`ClientEvent`]s on a channel, which
//! keeps it easy to drive from a GUI thread.
//!
//! Like Chatterino's `TwitchIrcServer`, a logged-in client opens two
//! connections: a read connection that joins channels and receives chat, and
//! a write connection that only sends. Twitch delivers our own messages to
//! the read connection like anyone else's, with our real badges, color and
//! emotes, so the UI never has to fake them.
//!
//! Like chatterino7's `TwitchReadConnectionPool`, the read side can also
//! join anonymously ([`ReadMode::Anonymous`]), or spread channels over
//! several anonymous connections that join without the per-user rate limit
//! ([`ReadMode::AnonymousParallel`]), which makes starting with many
//! channels much faster.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::Duration;

use chatterino_irc::IrcMessage;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::events::TwitchEvent;

/// Twitch's WebSocket IRC endpoint.
pub const TWITCH_IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

/// The nick of anonymous connections (`ANONYMOUS_USERNAME` in
/// `TwitchCommon.hpp`).
pub const ANONYMOUS_USERNAME: &str = "justinfan64537";

/// How many channels one parallel read connection holds
/// (`CHANNELS_PER_CONNECTION` in `TwitchReadConnectionPool.cpp`).
pub const CHANNELS_PER_CONNECTION: usize = 18;

/// How the read connection joins channels (chatterino7's
/// `TwitchReadConnectionMode`). Only matters when logged in: an anonymous
/// client always reads anonymously, on one connection unless
/// `AnonymousParallel` is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadMode {
    /// Join as the logged-in user, on one connection.
    #[default]
    Authenticated,
    /// Join as an anonymous user, on one connection. You don't show up in
    /// the viewer list.
    Anonymous,
    /// Join as an anonymous user on several connections of up to
    /// [`CHANNELS_PER_CONNECTION`] channels each. Twitch's join limit is per
    /// user or per anonymous connection, so these join without waiting.
    AnonymousParallel,
}

/// How the client logs in.
#[derive(Clone, PartialEq, Eq)]
pub enum Credentials {
    /// Read-only access as a random `justinfanNNNN` user.
    Anonymous,
    /// A logged-in user. `token` is the OAuth access token without `oauth:`.
    OAuth { login: String, token: String },
}

impl std::fmt::Debug for Credentials {
    // Never print the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Anonymous => f.write_str("Anonymous"),
            Self::OAuth { login, .. } => f
                .debug_struct("OAuth")
                .field("login", login)
                .finish_non_exhaustive(),
        }
    }
}

/// Settings for [`TwitchClient::connect`].
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub url: String,
    pub credentials: Credentials,
    /// How channels are read. See [`ReadMode`].
    pub read_mode: ReadMode,
    /// At most `join_budget` JOINs are sent in any `join_cooldown` window,
    /// like Chatterino's join `RatelimitBucket` (18 per 12.5 s; Twitch allows
    /// 20 per 10 s).
    pub join_budget: usize,
    pub join_cooldown: Duration,
    /// How often we send our own PING to detect dead connections.
    pub ping_interval: Duration,
    /// How long to wait for a PONG before reconnecting.
    pub pong_timeout: Duration,
    /// Longest wait between reconnect attempts.
    pub max_backoff: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            url: TWITCH_IRC_URL.to_owned(),
            credentials: Credentials::Anonymous,
            read_mode: ReadMode::Authenticated,
            join_budget: 18,
            join_cooldown: Duration::from_millis(12_500),
            ping_interval: Duration::from_secs(60),
            pong_timeout: Duration::from_secs(10),
            max_backoff: Duration::from_secs(60),
        }
    }
}

/// Something that happened on the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // Moved through a channel once; boxing buys nothing.
pub enum ClientEvent {
    /// Logged in and ready (Twitch sent the `001` welcome). `login` is the
    /// account's login, or the anonymous nick when not logged in.
    ///
    /// `channels` is `None` when this is the only read connection, so every
    /// channel is affected. With [`ReadMode::AnonymousParallel`] it lists the
    /// channels on the connection that changed.
    Connected {
        login: String,
        channels: Option<Vec<String>>,
    },
    /// The connection dropped; the client will retry after `retry_in`.
    /// `channels` works like in `Connected`; a parallel connection that
    /// never got welcomed lists no channels.
    Disconnected {
        reason: String,
        retry_in: Duration,
        channels: Option<Vec<String>>,
    },
    /// Twitch rejected the credentials. The client stops.
    AuthFailed { reason: String },
    /// A chat event.
    Event(TwitchEvent),
}

impl ClientEvent {
    /// Whether a `Connected` or `Disconnected` event is about `channel`.
    /// Other events are always `true`; they carry their own channel.
    pub fn affects_channel(&self, channel: &str) -> bool {
        match self {
            Self::Connected { channels, .. } | Self::Disconnected { channels, .. } => channels
                .as_ref()
                .is_none_or(|list| list.iter().any(|c| c == channel)),
            _ => true,
        }
    }
}

/// Errors from [`TwitchClient`] methods.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error("the client task has stopped")]
    Closed,
    #[error("sending messages requires logging in")]
    NotLoggedIn,
}

#[derive(Debug)]
enum Command {
    Join(String),
    Part(String),
    Send(IrcMessage),
    Shutdown,
}

/// Which of the two connections a task runs. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Joins channels and receives everything. Its status is what
    /// [`ClientEvent::Connected`] and friends report.
    Read,
    /// Sends messages. Only `USERSTATE` and `NOTICE` replies are passed on.
    Write,
}

/// A handle to a running client. Cloning it gives another handle to the
/// same connections. They close when every handle is dropped or
/// [`TwitchClient::shutdown`] is called.
#[derive(Debug, Clone)]
pub struct TwitchClient {
    read: mpsc::UnboundedSender<Command>,
    /// `None` when anonymous: there is nothing to send.
    write: Option<mpsc::UnboundedSender<Command>>,
}

impl TwitchClient {
    /// Starts the client on the current tokio runtime and returns a handle
    /// plus the receiver for its events.
    pub fn connect(config: ClientConfig) -> (Self, mpsc::UnboundedReceiver<ClientEvent>) {
        install_crypto_provider();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let write = (config.credentials != Credentials::Anonymous).then(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            let task = ReadTask {
                config: config.clone(),
                account: None,
                scoped: false,
            };
            tokio::spawn(run(task, Role::Write, rx, event_tx.clone()));
            tx
        });
        let (read, read_rx) = mpsc::unbounded_channel();
        let parallel = config.read_mode == ReadMode::AnonymousParallel;
        // The account's login is reported even when reading anonymously.
        let account = match &config.credentials {
            Credentials::OAuth { login, .. } => Some(login.to_lowercase()),
            Credentials::Anonymous => None,
        };
        let mut read_config = config;
        if read_config.read_mode != ReadMode::Authenticated {
            read_config.credentials = Credentials::Anonymous;
        }
        let read_task = ReadTask {
            config: read_config,
            account,
            scoped: false,
        };
        if parallel {
            tokio::spawn(run_pool(read_task, read_rx, event_tx));
        } else {
            tokio::spawn(run(read_task, Role::Read, read_rx, event_tx));
        }
        (Self { read, write }, event_rx)
    }

    /// Joins a channel. Channels are remembered and re-joined on reconnect.
    pub fn join(&self, channel: &str) -> Result<(), ClientError> {
        self.read_command(Command::Join(normalize_channel(channel)))
    }

    /// Leaves a channel.
    pub fn part(&self, channel: &str) -> Result<(), ClientError> {
        self.read_command(Command::Part(normalize_channel(channel)))
    }

    /// Sends a chat message to a channel.
    pub fn send_message(&self, channel: &str, text: &str) -> Result<(), ClientError> {
        self.write_command(Command::Send(privmsg(channel, text)))
    }

    /// [`TwitchClient::send_message`] with a random `client-nonce` tag, so the
    /// message looks like it came from the Twitch website (Technorino's
    /// `fakeWebChat`, `TwitchIrcServer::sendMessage`).
    pub fn send_message_as_webchat(&self, channel: &str, text: &str) -> Result<(), ClientError> {
        let mut msg = privmsg(channel, text);
        msg.tags.insert("client-nonce", client_nonce());
        self.write_command(Command::Send(msg))
    }

    /// Sends a chat message as a reply to `parent_message_id`.
    pub fn reply(
        &self,
        channel: &str,
        parent_message_id: &str,
        text: &str,
    ) -> Result<(), ClientError> {
        self.send_privmsg(channel, text, Some(parent_message_id))
    }

    /// Sends a raw IRC message on the write connection. Use with care.
    pub fn send_raw(&self, msg: IrcMessage) -> Result<(), ClientError> {
        self.write_command(Command::Send(msg))
    }

    /// Whether the client has no account and can only read.
    pub fn is_anonymous(&self) -> bool {
        self.write.is_none()
    }

    /// Closes the connections and stops the client tasks.
    pub fn shutdown(&self) {
        let _ = self.read.send(Command::Shutdown);
        if let Some(write) = &self.write {
            let _ = write.send(Command::Shutdown);
        }
    }

    fn send_privmsg(
        &self,
        channel: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<(), ClientError> {
        let mut msg = privmsg(channel, text);
        if let Some(parent) = reply_to {
            msg.tags.insert("reply-parent-msg-id", parent);
        }
        self.write_command(Command::Send(msg))
    }

    fn read_command(&self, cmd: Command) -> Result<(), ClientError> {
        self.read.send(cmd).map_err(|_| ClientError::Closed)
    }

    fn write_command(&self, cmd: Command) -> Result<(), ClientError> {
        let write = self.write.as_ref().ok_or(ClientError::NotLoggedIn)?;
        write.send(cmd).map_err(|_| ClientError::Closed)
    }
}

/// rustls needs a process-wide crypto provider for `wss://`. Install `ring`
/// unless the application already installed one, so the client keeps working
/// even if another dependency later enables a second provider. `ring` is used
/// over `aws-lc-rs` because it builds on Windows without CMake or NASM.
#[allow(deprecated)] // rustls marks ring as lacking post-quantum key exchange.
pub fn install_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Losing a race with another installer is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// A PRIVMSG of `text` to `channel`.
fn privmsg(channel: &str, text: &str) -> IrcMessage {
    // IRC lines can't contain line breaks.
    let text = text.replace(['\r', '\n'], " ");
    IrcMessage::new(
        "PRIVMSG",
        [format!("#{}", normalize_channel(channel)), text],
    )
}

/// 32 lowercase hex digits from four random 32-bit numbers, like
/// Technorino's nonce.
fn client_nonce() -> String {
    (0..4)
        .map(|_| format!("{:08x}", fastrand::u32(..)))
        .collect()
}

fn normalize_channel(channel: &str) -> String {
    channel.trim().trim_start_matches('#').to_lowercase()
}

/// Why a single connection ended.
enum SessionEnd {
    /// Reconnect after the usual backoff.
    Dropped(String),
    /// Twitch asked us to reconnect; do it right away.
    Reconnect,
    AuthFailed(String),
    /// The user asked to stop, or every handle was dropped.
    Shutdown,
}

/// State that survives reconnects.
struct State {
    channels: BTreeSet<String>,
    /// When recent JOINs were sent, for the join budget.
    join_times: VecDeque<Instant>,
}

/// What one connection task needs besides its commands.
#[derive(Clone)]
struct ReadTask {
    config: ClientConfig,
    /// The logged-in account, reported in `Connected` instead of the
    /// anonymous nick when reading anonymously.
    account: Option<String>,
    /// One of several parallel read connections: status events list its
    /// channels.
    scoped: bool,
}

/// `TwitchReadConnectionPoolMulti`: routes channels to anonymous
/// connections of up to [`CHANNELS_PER_CONNECTION`] channels, opening one
/// when all are full and closing one when its last channel is parted.
async fn run_pool(
    task: ReadTask,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<ClientEvent>,
) {
    struct Conn {
        tx: mpsc::UnboundedSender<Command>,
        channels: usize,
    }
    let mut task = task;
    task.scoped = true;
    // Twitch limits joins per user, and each anonymous connection counts as
    // its own user, so a connection can join its few channels at once.
    task.config.join_budget = CHANNELS_PER_CONNECTION;
    let mut conns: Vec<Conn> = Vec::new();
    let mut channels: HashMap<String, usize> = HashMap::new();
    while let Some(cmd) = commands.recv().await {
        match cmd {
            Command::Join(channel) => {
                if channels.contains_key(&channel) {
                    continue;
                }
                let index = match conns
                    .iter()
                    .position(|c| c.channels < CHANNELS_PER_CONNECTION)
                {
                    Some(i) => i,
                    None => {
                        let (tx, rx) = mpsc::unbounded_channel();
                        tracing::debug!(id = conns.len(), "opening read connection");
                        tokio::spawn(run(task.clone(), Role::Read, rx, events.clone()));
                        conns.push(Conn { tx, channels: 0 });
                        conns.len() - 1
                    }
                };
                conns[index].channels += 1;
                let _ = conns[index].tx.send(Command::Join(channel.clone()));
                channels.insert(channel, index);
            }
            Command::Part(channel) => {
                let Some(index) = channels.remove(&channel) else {
                    continue;
                };
                let _ = conns[index].tx.send(Command::Part(channel));
                conns[index].channels -= 1;
                if conns[index].channels == 0 {
                    tracing::debug!(id = index, "read connection has no more channels, closing");
                    let _ = conns[index].tx.send(Command::Shutdown);
                    conns.remove(index);
                    for i in channels.values_mut() {
                        if *i > index {
                            *i -= 1;
                        }
                    }
                }
            }
            Command::Send(_) => tracing::warn!("read connections don't send messages"),
            Command::Shutdown => break,
        }
    }
    for conn in conns {
        let _ = conn.tx.send(Command::Shutdown);
    }
}

async fn run(
    task: ReadTask,
    role: Role,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<ClientEvent>,
) {
    let mut state = State {
        channels: BTreeSet::new(),
        join_times: VecDeque::new(),
    };
    let config = &task.config;
    let mut failures: u32 = 0;
    loop {
        let (end, welcomed) = session(&task, role, &mut state, &mut commands, &events).await;
        if welcomed {
            failures = 0;
        }
        let reason = match end {
            SessionEnd::Shutdown => return,
            SessionEnd::AuthFailed(reason) => {
                // Both connections use the same token; report it once.
                if role == Role::Read {
                    let _ = events.send(ClientEvent::AuthFailed { reason });
                }
                return;
            }
            SessionEnd::Reconnect => {
                tracing::info!(?role, "server requested reconnect");
                continue;
            }
            SessionEnd::Dropped(reason) => reason,
        };

        let retry_in = backoff(failures, config.max_backoff);
        failures = failures.saturating_add(1);
        tracing::warn!(?role, %reason, ?retry_in, "disconnected");
        // The UI shows the read connection's status, like Chatterino.
        // A parallel connection only marks its own channels, and only once
        // it had joined them.
        let channels = task.scoped.then(|| {
            if welcomed {
                state.channels.iter().cloned().collect()
            } else {
                Vec::new()
            }
        });
        if role == Role::Read
            && events
                .send(ClientEvent::Disconnected {
                    reason,
                    retry_in,
                    channels,
                })
                .is_err()
        {
            return;
        }

        // Keep handling commands while we wait so joins are not lost.
        let wake = sleep(retry_in);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                () = &mut wake => break,
                cmd = commands.recv() => match cmd {
                    None | Some(Command::Shutdown) => return,
                    Some(Command::Join(c)) => { state.channels.insert(c); }
                    Some(Command::Part(c)) => { state.channels.remove(&c); }
                    Some(Command::Send(_)) => tracing::warn!("dropping message sent while disconnected"),
                },
            }
        }
    }
}

/// Exponential backoff with jitter: about 1s, 2s, 4s ... capped at `max`.
fn backoff(failures: u32, max: Duration) -> Duration {
    let base = Duration::from_secs(1).saturating_mul(1 << failures.min(10));
    let base = base.min(max);
    let jitter = Duration::from_millis(fastrand::u64(0..=base.as_millis() as u64 / 4));
    (base + jitter).min(max)
}

/// Runs one connection until it ends. Returns how it ended and whether we
/// got as far as the welcome message.
async fn session(
    task: &ReadTask,
    role: Role,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<ClientEvent>,
) -> (SessionEnd, bool) {
    let mut welcomed = false;
    let end = session_inner(task, role, state, commands, events, &mut welcomed).await;
    (end, welcomed)
}

async fn session_inner(
    task: &ReadTask,
    role: Role,
    state: &mut State,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<ClientEvent>,
    welcomed: &mut bool,
) -> SessionEnd {
    let config = &task.config;
    let ws = match tokio_tungstenite::connect_async(config.url.as_str()).await {
        Ok((ws, _)) => ws,
        Err(err) => return SessionEnd::Dropped(format!("connect failed: {err}")),
    };
    let (mut sink, mut stream) = ws.split();

    let (login, pass) = match &config.credentials {
        Credentials::Anonymous => (ANONYMOUS_USERNAME.to_owned(), None),
        Credentials::OAuth { login, token } => (
            login.to_lowercase(),
            Some(format!("oauth:{}", token.trim_start_matches("oauth:"))),
        ),
    };

    // Same capabilities as TwitchIrcServer::initializeConnection: the write
    // connection doesn't need JOIN/PART/NAMES.
    let caps = match role {
        Role::Read => "twitch.tv/tags twitch.tv/commands twitch.tv/membership",
        Role::Write => "twitch.tv/tags twitch.tv/commands",
    };
    let mut handshake = vec![IrcMessage::new("CAP", ["REQ", caps])];
    if let Some(pass) = pass {
        handshake.push(IrcMessage::new("PASS", [pass]));
    }
    handshake.push(IrcMessage::new("NICK", [login.clone()]));
    for msg in handshake {
        if let Err(err) = sink.send(WsMessage::text(msg.to_string())).await {
            return SessionEnd::Dropped(format!("send failed: {err}"));
        }
    }

    let mut pending_joins: VecDeque<String> = VecDeque::new();
    let mut ping_tick = interval(config.ping_interval);
    ping_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping_tick.reset(); // don't ping immediately
    let mut pong_deadline: Option<Instant> = None;

    loop {
        // Messages to write this iteration.
        let mut outgoing: Vec<IrcMessage> = Vec::new();

        // A join spends budget that comes back `join_cooldown` later.
        let now = Instant::now();
        while state
            .join_times
            .front()
            .is_some_and(|t| *t + config.join_cooldown <= now)
        {
            state.join_times.pop_front();
        }
        let next_join_at = if state.join_times.len() < config.join_budget.max(1) {
            now
        } else {
            state.join_times[0] + config.join_cooldown
        };

        tokio::select! {
            frame = stream.next() => {
                let text = match frame {
                    None => return SessionEnd::Dropped("connection closed".into()),
                    Some(Err(err)) => return SessionEnd::Dropped(format!("read failed: {err}")),
                    Some(Ok(WsMessage::Text(text))) => text,
                    Some(Ok(WsMessage::Close(frame))) => {
                        return SessionEnd::Dropped(format!("closed by server: {frame:?}"));
                    }
                    Some(Ok(_)) => continue,
                };
                // One WebSocket frame can carry several IRC lines.
                for line in text.split("\r\n").filter(|l| !l.is_empty()) {
                    let msg = match IrcMessage::parse(line) {
                        Ok(msg) => msg,
                        Err(err) => {
                            tracing::warn!(%err, line, "unparseable line");
                            continue;
                        }
                    };
                    match msg.command.as_str() {
                        "PING" => {
                            outgoing.push(IrcMessage::new("PONG", msg.params.clone()));
                            continue;
                        }
                        "PONG" => {
                            pong_deadline = None;
                            continue;
                        }
                        "001" => {
                            *welcomed = true;
                            if role == Role::Write {
                                tracing::debug!("write connection ready");
                                continue;
                            }
                            pending_joins = state.channels.iter().cloned().collect();
                            let connected = ClientEvent::Connected {
                                login: task.account.clone().unwrap_or_else(|| login.clone()),
                                channels: task.scoped.then(|| state.channels.iter().cloned().collect()),
                            };
                            if events.send(connected).is_err() {
                                return SessionEnd::Shutdown;
                            }
                            continue;
                        }
                        "NOTICE" if !*welcomed && is_auth_failure(&msg) => {
                            return SessionEnd::AuthFailed(msg.trailing().unwrap_or_default().to_owned());
                        }
                        _ => {}
                    }
                    let event = TwitchEvent::from_irc(msg);
                    if event == TwitchEvent::Reconnect {
                        return SessionEnd::Reconnect;
                    }
                    // TwitchIrcServer::writeConnectionMessageReceived only
                    // handles replies to what we sent.
                    if role == Role::Write
                        && !matches!(event, TwitchEvent::UserState { .. } | TwitchEvent::Notice { .. })
                    {
                        continue;
                    }
                    if events.send(ClientEvent::Event(event)).is_err() {
                        return SessionEnd::Shutdown;
                    }
                }
            }
            cmd = commands.recv() => match cmd {
                None | Some(Command::Shutdown) => {
                    let _ = sink.send(WsMessage::Close(None)).await;
                    return SessionEnd::Shutdown;
                }
                Some(Command::Join(channel)) => {
                    if state.channels.insert(channel.clone()) && *welcomed {
                        pending_joins.push_back(channel);
                    }
                }
                Some(Command::Part(channel)) => {
                    if state.channels.remove(&channel) {
                        pending_joins.retain(|c| *c != channel);
                        if *welcomed {
                            outgoing.push(IrcMessage::new("PART", [format!("#{channel}")]));
                        }
                    }
                }
                Some(Command::Send(msg)) => {
                    if *welcomed {
                        outgoing.push(msg);
                    } else {
                        tracing::warn!("dropping message sent before login finished");
                    }
                }
            },
            () = sleep_until(next_join_at), if !pending_joins.is_empty() => {
                if let Some(channel) = pending_joins.pop_front() {
                    state.join_times.push_back(Instant::now());
                    outgoing.push(IrcMessage::new("JOIN", [format!("#{channel}")]));
                }
            }
            _ = ping_tick.tick() => {
                if pong_deadline.is_none() {
                    outgoing.push(IrcMessage::new("PING", ["chatterino"]));
                    pong_deadline = Some(Instant::now() + config.pong_timeout);
                }
            }
            () = sleep_until(pong_deadline.unwrap_or_else(far_future)), if pong_deadline.is_some() => {
                return SessionEnd::Dropped("ping timeout".into());
            }
        }

        for msg in outgoing {
            tracing::trace!(%msg, "send");
            if let Err(err) = sink.send(WsMessage::text(msg.to_string())).await {
                return SessionEnd::Dropped(format!("send failed: {err}"));
            }
        }
    }
}

fn is_auth_failure(msg: &IrcMessage) -> bool {
    let text = msg.trailing().unwrap_or_default();
    text.contains("Login authentication failed") || text.contains("Improperly formatted auth")
}

fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(86_400 * 365)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let max = Duration::from_secs(60);
        let first = backoff(0, max);
        assert!(first >= Duration::from_secs(1) && first <= Duration::from_millis(1250));
        let fourth = backoff(3, max);
        assert!(fourth >= Duration::from_secs(8) && fourth <= Duration::from_secs(10));
        assert_eq!(backoff(30, max), max);
    }

    #[test]
    fn normalizes_channels() {
        assert_eq!(normalize_channel(" #Pajlada "), "pajlada");
    }

    #[test]
    fn debug_hides_token() {
        let creds = Credentials::OAuth {
            login: "me".into(),
            token: "secret".into(),
        };
        assert!(!format!("{creds:?}").contains("secret"));
    }
}
