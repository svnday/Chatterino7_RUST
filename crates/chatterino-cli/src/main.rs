//! `chatterino-cli`: prints Twitch chat to the terminal.
//!
//! ```sh
//! cargo run -p chatterino-cli -- pajlada forsen
//! ```
//!
//! Set `RUST_LOG=chatterino_twitch=debug` for connection details. To log in,
//! set `TWITCH_LOGIN` and `TWITCH_TOKEN`; then lines typed into the terminal
//! are sent to the first channel.

use chatterino_twitch::{ClientConfig, ClientEvent, Credentials, TwitchClient, TwitchEvent};
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "chatterino_twitch=error".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let channels: Vec<String> = std::env::args().skip(1).collect();
    if channels.is_empty() {
        eprintln!("usage: chatterino-cli <channel> [channel...]");
        std::process::exit(2);
    }

    let credentials = match (std::env::var("TWITCH_LOGIN"), std::env::var("TWITCH_TOKEN")) {
        (Ok(login), Ok(token)) => Credentials::OAuth { login, token },
        _ => Credentials::Anonymous,
    };
    let logged_in = credentials != Credentials::Anonymous;

    let (client, mut events) = TwitchClient::connect(ClientConfig {
        credentials,
        ..ClientConfig::default()
    });
    for channel in &channels {
        client.join(channel).expect("client stopped");
    }

    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(event) => print_event(event),
                None => break,
            },
            line = stdin.next_line(), if logged_in => match line {
                Ok(Some(line)) if !line.trim().is_empty() => {
                    if let Err(err) = client.send_message(&channels[0], &line) {
                        eprintln!("! could not send: {err}");
                    }
                }
                Ok(Some(_)) => {}
                _ => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    client.shutdown();
}

fn print_event(event: ClientEvent) {
    match event {
        ClientEvent::Connected { login, .. } => eprintln!("* connected as {login}"),
        ClientEvent::Disconnected {
            reason, retry_in, ..
        } => {
            eprintln!("* disconnected ({reason}), retrying in {retry_in:.1?}");
        }
        ClientEvent::AuthFailed { reason } => eprintln!("* login failed: {reason}"),
        ClientEvent::Event(TwitchEvent::Message(m)) => {
            let badges: Vec<&str> = m.badges.iter().map(|b| b.name.as_str()).collect();
            let badges = if badges.is_empty() {
                String::new()
            } else {
                format!("[{}] ", badges.join(","))
            };
            let name = match m.color {
                Some(c) => format!(
                    "\x1b[38;2;{};{};{}m{}\x1b[0m",
                    c.r, c.g, c.b, m.display_name
                ),
                None => m.display_name.clone(),
            };
            let sep = if m.is_action { " " } else { ": " };
            println!("#{} {badges}{name}{sep}{}", m.channel, m.text);
        }
        ClientEvent::Event(TwitchEvent::UserNotice(n)) => {
            println!("#{} * {}", n.channel, n.system_message);
        }
        ClientEvent::Event(TwitchEvent::Notice { channel, text, .. }) => {
            println!("#{} * {text}", channel.unwrap_or_default());
        }
        ClientEvent::Event(TwitchEvent::ClearChat {
            channel,
            target_login: Some(user),
            duration_secs,
            ..
        }) => match duration_secs {
            Some(secs) => println!("#{channel} * {user} was timed out for {secs}s"),
            None => println!("#{channel} * {user} was banned"),
        },
        ClientEvent::Event(_) => {}
    }
}
