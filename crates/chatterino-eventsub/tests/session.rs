//! EventSub against a local WebSocket server and a local Helix.

use std::collections::BTreeMap;
use std::time::Duration;

use chatterino_eventsub::EventSub;
use chatterino_helix::{Helix, SubscriptionRequest};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// A WebSocket server: each accepted connection gets a welcome with session
/// `s<n>`; the test sends text to the latest connection, or `None` to drop it.
async fn ws_server() -> (
    String,
    mpsc::UnboundedSender<Option<String>>,
    mpsc::UnboundedReceiver<usize>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let (send, mut send_rx) = mpsc::unbounded_channel::<Option<String>>();
    let (connected_tx, connected) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            n += 1;
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            ws.send(Message::text(welcome(&format!("s{n}"))))
                .await
                .unwrap();
            let _ = connected_tx.send(n);
            loop {
                tokio::select! {
                    msg = ws.next() => if !matches!(msg, Some(Ok(_))) { break },
                    out = send_rx.recv() => match out {
                        Some(Some(text)) => ws.send(Message::text(text)).await.unwrap(),
                        _ => break,
                    },
                }
            }
        }
    });
    (url, send, connected)
}

fn welcome(session: &str) -> String {
    format!(
        r#"{{"metadata":{{"message_type":"session_welcome"}},"payload":{{"session":{{"id":"{session}","keepalive_timeout_seconds":30}}}}}}"#
    )
}

/// A Helix stand-in that records `POST eventsub/subscriptions` bodies.
async fn helix_server() -> (String, mpsc::UnboundedReceiver<serde_json::Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/helix/", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let (mut tcp, _) = listener.accept().await.unwrap();
            n += 1;
            let mut buf = vec![0; 16384];
            let mut len = 0;
            // Read until the body (Content-Length) is complete.
            loop {
                let read = tcp.read(&mut buf[len..]).await.unwrap();
                len += read;
                let text = String::from_utf8_lossy(&buf[..len]).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let want = head
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= want {
                        let _ = tx.send(serde_json::from_str(body).unwrap_or_default());
                        break;
                    }
                }
                if read == 0 {
                    break;
                }
            }
            let body = format!(r#"{{"data":[{{"id":"sub{n}"}}]}}"#);
            let response = format!(
                "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            tcp.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (url, rx)
}

fn request() -> SubscriptionRequest {
    SubscriptionRequest {
        subscription_type: "channel.moderate".into(),
        subscription_version: "2".into(),
        owner_user_id: "117166826".into(),
        conditions: BTreeMap::from([
            ("broadcaster_user_id".into(), "11148817".into()),
            ("moderator_user_id".into(), "117166826".into()),
        ]),
    }
}

fn notification(action: &str) -> String {
    format!(
        r#"{{"metadata":{{"message_type":"notification","message_timestamp":"2025-02-01T12:02:16Z","subscription_type":"channel.moderate","subscription_version":"2"}},"payload":{{"event":{{"action":"{action}"}}}}}}"#
    )
}

async fn next<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("timed out")
        .expect("closed")
}

#[tokio::test]
async fn subscribes_receives_and_recovers() {
    let (ws_url, ws_send, mut connected) = ws_server().await;
    let (helix_url, mut posts) = helix_server().await;
    let helix = Helix::with_base_url(chatterino_providers::http_client(), &helix_url);
    helix.update("client", "token");
    let (eventsub, mut notifications) = EventSub::start(&ws_url, helix);

    eventsub.subscribe(request());
    assert_eq!(next(&mut connected).await, 1);
    // Subscribed with the session from the welcome.
    let body = next(&mut posts).await;
    assert_eq!(body["type"], "channel.moderate");
    assert_eq!(body["version"], "2");
    assert_eq!(body["condition"]["broadcaster_user_id"], "11148817");
    assert_eq!(body["transport"]["method"], "websocket");
    assert_eq!(body["transport"]["session_id"], "s1");

    ws_send.send(Some(notification("clear"))).unwrap();
    let n = next(&mut notifications).await;
    assert_eq!(n.subscription_type, "channel.moderate");
    assert_eq!(n.event["action"], "clear");

    // A lost connection: connect again and resubscribe on the new session.
    ws_send.send(None).unwrap();
    assert_eq!(next(&mut connected).await, 2);
    let body = next(&mut posts).await;
    assert_eq!(body["transport"]["session_id"], "s2");
    ws_send.send(Some(notification("slow"))).unwrap();
    assert_eq!(next(&mut notifications).await.event["action"], "slow");

    // session_reconnect: move to the new URL, keeping the subscriptions.
    ws_send
        .send(Some(format!(
            r#"{{"metadata":{{"message_type":"session_reconnect"}},"payload":{{"session":{{"id":"s2","reconnect_url":"{ws_url}"}}}}}}"#
        )))
        .unwrap();
    assert_eq!(next(&mut connected).await, 3);
    ws_send.send(Some(notification("emoteonly"))).unwrap();
    assert_eq!(next(&mut notifications).await.event["action"], "emoteonly");
    assert!(
        posts.try_recv().is_err(),
        "no new subscription after a reconnect URL"
    );
}

/// A WebSocket server that serves every connection at once, each with a
/// welcome for session `c<n>`, and keeps them open.
async fn concurrent_ws_server() -> (String, mpsc::UnboundedReceiver<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let (connected_tx, connected) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            n += 1;
            let connected_tx = connected_tx.clone();
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                ws.send(Message::text(welcome(&format!("c{n}"))))
                    .await
                    .unwrap();
                let _ = connected_tx.send(n);
                while let Some(Ok(_)) = ws.next().await {}
            });
        }
    });
    (url, connected)
}

fn request_for(room: &str) -> SubscriptionRequest {
    let mut r = request();
    r.conditions
        .insert("broadcaster_user_id".into(), room.to_owned());
    r
}

#[tokio::test]
async fn a_full_connection_makes_the_next_subscriptions_open_another() {
    let (ws_url, mut connected) = concurrent_ws_server().await;
    let (helix_url, mut posts) = helix_server().await;
    let helix = Helix::with_base_url(chatterino_providers::http_client(), &helix_url);
    helix.update("client", "token");
    // Two subscriptions per connection.
    let (eventsub, _notifications) = EventSub::start_with_limit(&ws_url, helix, 2);

    let mut sessions = Vec::new();
    for room in ["1", "2", "3", "4", "5"] {
        eventsub.subscribe(request_for(room));
        let body = next(&mut posts).await;
        sessions.push(body["transport"]["session_id"].as_str().unwrap().to_owned());
    }
    sessions.sort();
    assert_eq!(sessions, ["c1", "c1", "c2", "c2", "c3"]);
    assert_eq!(next(&mut connected).await, 1);
    assert_eq!(next(&mut connected).await, 2);
    assert_eq!(next(&mut connected).await, 3);

    // Twitch allows three: the sixth waits instead of opening a fourth.
    eventsub.subscribe(request_for("6"));
    let fourth = tokio::time::timeout(Duration::from_secs(2), connected.recv()).await;
    assert!(fourth.is_err(), "no fourth connection");
    // Room frees up on c3.
    eventsub.unsubscribe(request_for("5"));
    let body = next(&mut posts).await;
    // (The DELETE for room 5 isn't recorded: it has no JSON body.)
    let body = if body["transport"].is_null() {
        next(&mut posts).await
    } else {
        body
    };
    assert_eq!(body["condition"]["broadcaster_user_id"], "6");
    assert_eq!(body["transport"]["session_id"], "c3");
}
