//! Drives the client against a local fake Twitch server.

use std::time::Duration;

use chatterino_twitch::{
    CHANNELS_PER_CONNECTION, ClientConfig, ClientError, ClientEvent, Credentials, ReadMode,
    TwitchClient, TwitchEvent,
};
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

type Ws = WebSocketStream<TcpStream>;

const WAIT: Duration = Duration::from_secs(5);

async fn accept(listener: &TcpListener) -> Ws {
    let (tcp, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(tcp).await.unwrap()
}

/// Reads frames until one contains a line starting with `prefix`.
async fn expect_line(ws: &mut Ws, prefix: &str) -> String {
    loop {
        let frame = timeout(WAIT, ws.next())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {prefix:?}"))
            .expect("client closed")
            .unwrap();
        if let Message::Text(text) = frame {
            for line in text.split("\r\n") {
                if line.starts_with(prefix) {
                    return line.to_owned();
                }
            }
        }
    }
}

async fn send(ws: &mut Ws, line: &str) {
    ws.send(Message::text(format!("{line}\r\n"))).await.unwrap();
}

async fn next_event(events: &mut UnboundedReceiver<ClientEvent>) -> ClientEvent {
    timeout(WAIT, events.recv()).await.unwrap().unwrap()
}

/// A logged-in client opens a read and a write connection, in either order.
/// Tells them apart by the capabilities they request: only the read
/// connection asks for `twitch.tv/membership`. Returns `(read, write)`.
async fn accept_read_and_write(listener: &TcpListener) -> (Ws, Ws) {
    let mut a = accept(listener).await;
    let mut b = accept(listener).await;
    let a_caps = expect_line(&mut a, "CAP REQ").await;
    let b_caps = expect_line(&mut b, "CAP REQ").await;
    assert_ne!(
        a_caps.contains("membership"),
        b_caps.contains("membership"),
        "{a_caps} / {b_caps}"
    );
    if a_caps.contains("membership") {
        (a, b)
    } else {
        (b, a)
    }
}

fn oauth(login: &str, token: &str) -> Credentials {
    Credentials::OAuth {
        login: login.into(),
        token: token.into(),
    }
}

fn config(listener: &TcpListener, credentials: Credentials) -> ClientConfig {
    ClientConfig {
        url: format!("ws://{}", listener.local_addr().unwrap()),
        credentials,
        ..ClientConfig::default()
    }
}

#[tokio::test]
async fn anonymous_read_join_and_server_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, Credentials::Anonymous));
    client.join("#Pajlada").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "CAP REQ").await;
    let nick = expect_line(&mut ws, "NICK").await;
    assert!(nick.starts_with("NICK justinfan"), "{nick}");

    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #pajlada");

    send(&mut ws, "PING :tmi.twitch.tv").await;
    assert_eq!(expect_line(&mut ws, "PONG").await, "PONG tmi.twitch.tv");

    send(
        &mut ws,
        "@display-name=Bob;color=#FF0000 :bob!bob@bob.tmi.twitch.tv PRIVMSG #pajlada :hello",
    )
    .await;
    match next_event(&mut events).await {
        ClientEvent::Event(TwitchEvent::Message(m)) => {
            assert_eq!(m.display_name, "Bob");
            assert_eq!(m.text, "hello");
        }
        other => panic!("unexpected {other:?}"),
    }

    assert_eq!(
        client.send_message("pajlada", "hi"),
        Err(ClientError::NotLoggedIn)
    );

    // Twitch asks us to reconnect: the client should come back and rejoin.
    send(&mut ws, ":tmi.twitch.tv RECONNECT").await;
    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #pajlada");

    client.part("pajlada").unwrap();
    assert_eq!(expect_line(&mut ws, "PART").await, "PART #pajlada");

    client.shutdown();
    assert!(timeout(WAIT, events.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn oauth_login_sends_messages_and_replies() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, oauth("Me", "abc123")));

    let (mut read, mut ws) = accept_read_and_write(&listener).await;
    for conn in [&mut read, &mut ws] {
        assert_eq!(expect_line(conn, "PASS").await, "PASS oauth:abc123");
        assert_eq!(expect_line(conn, "NICK").await, "NICK me");
        send(conn, ":tmi.twitch.tv 001 me :Welcome, GLHF!").await;
    }
    // Only the read connection reports its status.
    assert_eq!(
        next_event(&mut events).await,
        ClientEvent::Connected {
            login: "me".into(),
            channels: None
        }
    );
    assert!(
        timeout(Duration::from_millis(200), events.recv())
            .await
            .is_err()
    );

    client.send_message("chan", "hello\nworld").unwrap();
    assert_eq!(
        expect_line(&mut ws, "PRIVMSG").await,
        "PRIVMSG #chan :hello world"
    );
    client.reply("chan", "parent-1", "yes").unwrap();
    assert_eq!(
        expect_line(&mut ws, "@reply-parent-msg-id").await,
        "@reply-parent-msg-id=parent-1 PRIVMSG #chan yes"
    );
    client.send_message_as_webchat("chan", "hey").unwrap();
    let line = expect_line(&mut ws, "@client-nonce").await;
    let nonce = line
        .strip_prefix("@client-nonce=")
        .and_then(|l| l.strip_suffix(" PRIVMSG #chan hey"))
        .unwrap();
    assert_eq!(nonce.len(), 32);
    assert!(
        nonce
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    );
}

#[tokio::test]
async fn auth_failure_stops_the_client() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (_client, mut events) = TwitchClient::connect(config(&listener, oauth("me", "bad")));

    let (mut read, mut write) = accept_read_and_write(&listener).await;
    for conn in [&mut read, &mut write] {
        expect_line(conn, "NICK").await;
        send(conn, ":tmi.twitch.tv NOTICE * :Login authentication failed").await;
    }
    // Reported once, though both connections failed.
    assert_eq!(
        next_event(&mut events).await,
        ClientEvent::AuthFailed {
            reason: "Login authentication failed".into()
        }
    );
    assert!(timeout(WAIT, events.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn dropped_connection_retries_with_backoff() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, Credentials::Anonymous));
    client.join("chan").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    drop(ws);

    match next_event(&mut events).await {
        ClientEvent::Disconnected { retry_in, .. } => {
            assert!(retry_in <= Duration::from_millis(1250), "{retry_in:?}");
        }
        other => panic!("unexpected {other:?}"),
    }
    // Joined while disconnected: should be joined after the reconnect.
    client.join("other").unwrap();

    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome").await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #chan");
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #other");
}

/// chatterino7's anonymous read mode: logged in, but the read connection
/// joins as `justinfan64537`. `Connected` still reports the account.
#[tokio::test]
async fn anonymous_read_mode_reads_as_justinfan() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(ClientConfig {
        read_mode: ReadMode::Anonymous,
        ..config(&listener, oauth("Me", "abc123"))
    });
    client.join("chan").unwrap();

    let (mut read, mut write) = accept_read_and_write(&listener).await;
    assert_eq!(expect_line(&mut read, "NICK").await, "NICK justinfan64537");
    assert_eq!(expect_line(&mut write, "PASS").await, "PASS oauth:abc123");
    send(&mut read, ":tmi.twitch.tv 001 justinfan64537 :Welcome").await;
    assert_eq!(
        next_event(&mut events).await,
        ClientEvent::Connected {
            login: "me".into(),
            channels: None
        }
    );
    assert_eq!(expect_line(&mut read, "JOIN").await, "JOIN #chan");
    assert!(!client.is_anonymous(), "can still send");
}

/// `TwitchReadConnectionPoolMulti`: channels are spread over anonymous
/// connections of up to 18 channels that join without waiting, and a
/// connection closes when its last channel is parted.
#[tokio::test]
async fn parallel_read_mode_spreads_channels() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(ClientConfig {
        read_mode: ReadMode::AnonymousParallel,
        // A tiny budget proves the parallel connections ignore it.
        join_budget: 1,
        join_cooldown: Duration::from_secs(60),
        ..config(&listener, Credentials::Anonymous)
    });
    let names: Vec<String> = (0..20).map(|i| format!("c{i:02}")).collect();
    for name in &names {
        client.join(name).unwrap();
    }

    let mut first = accept(&listener).await;
    let mut second = accept(&listener).await;
    for ws in [&mut first, &mut second] {
        assert_eq!(expect_line(ws, "NICK").await, "NICK justinfan64537");
        send(ws, ":tmi.twitch.tv 001 justinfan64537 :Welcome").await;
    }
    let mut sizes = Vec::new();
    for _ in 0..2 {
        match next_event(&mut events).await {
            ClientEvent::Connected {
                channels: Some(list),
                ..
            } => sizes.push(list.len()),
            other => panic!("unexpected {other:?}"),
        }
    }
    sizes.sort_unstable();
    assert_eq!(sizes, [2, CHANNELS_PER_CONNECTION]);

    // Every channel is joined right away, in well under the cooldown.
    let a = count_joins(&mut first, CHANNELS_PER_CONNECTION).await;
    let b = count_joins(&mut second, CHANNELS_PER_CONNECTION).await;
    assert_eq!(a + b, names.len(), "{a} + {b}");
    let mut small = if a == 2 { first } else { second };

    // c18 and c19 live on the small connection; parting both closes it.
    client.part("c18").unwrap();
    client.part("c19").unwrap();
    assert_eq!(expect_line(&mut small, "PART").await, "PART #c18");
    assert_eq!(expect_line(&mut small, "PART").await, "PART #c19");
    let closed = timeout(WAIT, async {
        loop {
            match small.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "empty connection should close");
}

/// Reads `JOIN`s until `n` arrived or a short pause. Returns how many.
async fn count_joins(ws: &mut Ws, n: usize) -> usize {
    let mut joins = 0;
    while joins < n {
        let Ok(Some(Ok(frame))) = timeout(Duration::from_millis(500), ws.next()).await else {
            break;
        };
        if let Message::Text(text) = frame {
            joins += text.split("\r\n").filter(|l| l.starts_with("JOIN")).count();
        }
    }
    joins
}

/// Regression test: a `wss://` URL must reach the TLS handshake instead of
/// panicking because rustls has no crypto provider.
#[tokio::test]
async fn tls_connect_does_not_panic() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("wss://localhost:{}", listener.local_addr().unwrap().port());
    let (_client, mut events) = TwitchClient::connect(ClientConfig {
        url,
        ..ClientConfig::default()
    });
    // Accept and immediately drop: the TLS handshake fails cleanly.
    let (tcp, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    drop(tcp);
    match next_event(&mut events).await {
        ClientEvent::Disconnected { reason, .. } => {
            assert!(reason.contains("connect failed"), "{reason}")
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn parses_validate_response() {
    // Shape documented at https://dev.twitch.tv/docs/authentication/validate-tokens/
    let info: chatterino_twitch::TokenInfo = serde_json::from_str(
        r#"{"client_id":"wbmytr93xzw8zbg0p1izqyzzc5mbiz","login":"twitchdev","scopes":["channel:read:subscriptions","chat:read","chat:edit"],"user_id":"141981764","expires_in":5520838}"#,
    )
    .unwrap();
    assert_eq!(info.login, "twitchdev");
    assert!(info.can_chat());
    assert_eq!(info.expires_in, Some(5_520_838));
}

#[tokio::test]
async fn sends_the_whole_message() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, oauth("me", "abc")));
    let (mut read, mut ws) = accept_read_and_write(&listener).await;
    for conn in [&mut read, &mut ws] {
        expect_line(conn, "NICK").await;
        send(conn, ":tmi.twitch.tv 001 me :Welcome").await;
    }
    next_event(&mut events).await;
    for text in [
        "testing rust chatterino build @iDIni OkayChamp",
        "OkayChamp",
        "a :colon in the middle",
    ] {
        client.send_message("chan", text).unwrap();
        let line = expect_line(&mut ws, "PRIVMSG").await;
        let parsed = chatterino_twitch::irc::IrcMessage::parse(&line).unwrap();
        assert_eq!(parsed.trailing(), Some(text), "sent line: {line}");
    }
}

/// Ported from TwitchIrcServer: joins go on the read connection, messages on
/// the write connection, and our own message comes back on the read
/// connection with the tags Twitch gives it.
#[tokio::test]
async fn reads_and_writes_on_separate_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(config(&listener, oauth("me", "abc")));
    assert!(!client.is_anonymous());
    client.join("chan").unwrap();

    let (mut read, mut write) = accept_read_and_write(&listener).await;
    for conn in [&mut read, &mut write] {
        expect_line(conn, "NICK").await;
        send(conn, ":tmi.twitch.tv 001 me :Welcome").await;
    }
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Connected { .. }
    ));
    assert_eq!(expect_line(&mut read, "JOIN").await, "JOIN #chan");

    client.send_message("chan", "hi there").unwrap();
    assert_eq!(
        expect_line(&mut write, "PRIVMSG").await,
        "PRIVMSG #chan :hi there"
    );

    // Chat on the write connection is ignored; its USERSTATE reply is kept.
    send(
        &mut write,
        ":other!other@other.tmi.twitch.tv PRIVMSG #chan :ignored",
    )
    .await;
    send(
        &mut write,
        "@badges=moderator/1 :tmi.twitch.tv USERSTATE #chan",
    )
    .await;
    assert!(matches!(
        next_event(&mut events).await,
        ClientEvent::Event(TwitchEvent::UserState { .. })
    ));

    // Our own message, as Twitch delivers it to the read connection.
    send(
        &mut read,
        "@badges=moderator/1;color=#FF0000;display-name=Me :me!me@me.tmi.twitch.tv PRIVMSG #chan :hi there",
    )
    .await;
    match next_event(&mut events).await {
        ClientEvent::Event(TwitchEvent::Message(m)) => {
            assert_eq!(m.sender_login, "me");
            assert_eq!(m.text, "hi there");
            assert_eq!(m.badges[0].name, "moderator");
        }
        other => panic!("unexpected {other:?}"),
    }

    // A dropped write connection isn't reported; the read one is fine.
    drop(write);
    assert!(
        timeout(Duration::from_millis(300), events.recv())
            .await
            .is_err()
    );
    let mut write = accept(&listener).await;
    assert_eq!(
        expect_line(&mut write, "CAP REQ").await,
        "CAP REQ :twitch.tv/tags twitch.tv/commands"
    );
}

/// Ported from RatelimitBucket: at most `join_budget` joins per cooldown.
#[tokio::test]
async fn joins_are_rate_limited() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut events) = TwitchClient::connect(ClientConfig {
        join_budget: 2,
        join_cooldown: Duration::from_millis(500),
        ..config(&listener, Credentials::Anonymous)
    });
    for channel in ["a", "b", "c"] {
        client.join(channel).unwrap();
    }
    let mut ws = accept(&listener).await;
    expect_line(&mut ws, "NICK").await;
    send(&mut ws, ":tmi.twitch.tv 001 justinfan1 :Welcome").await;
    next_event(&mut events).await;

    let start = tokio::time::Instant::now();
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #a");
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #b");
    assert!(start.elapsed() < Duration::from_millis(250));
    assert_eq!(expect_line(&mut ws, "JOIN").await, "JOIN #c");
    assert!(
        start.elapsed() >= Duration::from_millis(450),
        "{:?}",
        start.elapsed()
    );
}
