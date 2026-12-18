# Chatterino in Rust: roadmap

This repository was rebuilt in Rust. The original C++/Qt source (chatterino7)
was the reference implementation until the Rust version reached parity, and
was then removed from the tree; it stays in git history (the last commit with
it is `c24d898`). The Rust code lives in the Cargo workspace at the repo root
(`Cargo.toml`, `crates/`).

**This is a port, not a reimagining.** Every feature is built by first reading
the C++ files that implement it and reproducing their behavior. `PARITY.md`
inventories every C++ feature with its source files and Rust status, and
each pull request lists the C++ files it was ported from.

## Stack

| Concern             | Choice                                                                               | Why                                                                                                                                |
| ------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------- |
| GUI                 | [egui](https://github.com/emilk/egui) via `eframe` (wgpu backend)                    | Chatterino is mostly one large custom-drawn chat view; immediate mode makes that easy and builds on Windows with no C++ toolchain. |
| Async runtime       | `tokio`                                                                              | Standard for networking; the GUI thread talks to it over channels.                                                                 |
| Twitch chat         | IRC over WebSocket (`tokio-tungstenite` + `rustls`) to `irc-ws.chat.twitch.tv`       | Same protocol Chatterino uses today.                                                                                               |
| Twitch events / API | Helix REST (`reqwest`), EventSub WebSocket                                           | Replaces PubSub, which Twitch has shut down.                                                                                       |
| Emotes              | BTTV, FFZ, 7TV REST + 7TV EventAPI; images decoded with `image` (GIF/WebP animation) | Same providers as Chatterino.                                                                                                      |
| Settings            | `serde` + JSON, compatible import of Chatterino's `settings.json` where practical    | Lets users bring their tabs and highlights over.                                                                                   |
| Credentials         | `keyring` (Windows Credential Manager, macOS Keychain, Secret Service)               | Matches Chatterino's keychain use.                                                                                                 |
| Plugins             | Lua via `mlua`                                                                       | Chatterino's plugin system is Lua.                                                                                                 |
| Logging             | `tracing`                                                                            |                                                                                                                                    |

## Workspace layout

| Crate                  | Purpose                                                                     | Status  |
| ---------------------- | --------------------------------------------------------------------------- | ------- |
| `chatterino-irc`       | IRCv3 parsing/serialization, no networking                                  | Done    |
| `chatterino-twitch`    | Twitch IRC connection, typed chat events, reconnects                        | Done    |
| `chatterino-cli`       | Terminal tool that prints chat, for testing the core                        | Done    |
| `chatterino-core`      | Message model, channels, highlights, settings                               | Started |
| `chatterino-providers` | Emote/badge providers (Twitch, BTTV, FFZ, 7TV); images are drawn by the app | Started |
| `chatterino-app`       | The egui desktop app (`chatterino` binary)                                  | Started |

## Phases

Derived from the feature inventory in `PARITY.md`.

1. **Foundation** ✅: workspace, CI, IRC parser, Twitch IRC connection,
   chat CLI.
2. **Core client parity** (in progress): login dialog ✅; tabs that hold
   split containers with the C++ `window-layout.json` format; separate
   read and write connections so your own messages arrive from Twitch;
   C++ color normalization, default colors and timestamp format; full
   `IrcMessageHandler` behavior; recent messages on join; send rate
   limits; settings storage using the C++ setting keys; a virtualized,
   smooth-scrolling chat view.
3. **Rich messages**: image loading and disk cache with animation; Twitch,
   BTTV, FFZ and 7TV emotes with live updates; emoji; all badge
   providers; links, link previews and thumbnails; mentions; cheers;
   text selection, copy and the message context menu; tooltips.
4. **Chatterino UI**: split header and its menus, select-channel dialog
   with the special channels (whispers, mentions, live, AutoMod), user
   card, reply threads, whispers, emote popup, tab completion, themes
   (Dark, Light, Black, White, custom), fonts, the settings dialog with
   the General and Accounts pages.
5. **Twitch platform**: Helix client, EventSub, PubSub, live status,
   moderation buttons and all built-in commands, chatter list, pinned
   messages, channel points, shared chat, followed channels window.
6. **Power features**: highlights, ignores, filter language, nicknames
   and user notes, custom commands, hotkeys, search, chat logs,
   notifications and sounds, streamer mode, Streamlink and custom
   players, spell check, image upload, similar-message hiding, overlay
   window, quick switcher, pronouns.
7. **Plugins and release**: Lua plugins with the `c2` API, browser
   extension, updates, crash handler, command-line arguments, importing
   C++ settings, installers (Windows first), and retiring the C++ source.

Each phase ships as a series of small reviewable pull requests.

## Building

```sh
cargo test --workspace
cargo run -p chatterino-cli -- pajlada     # print a channel's chat
cargo run -p chatterino-app -- pajlada     # open the desktop app with a tab

# Offline UI development against a fake chat server:
cargo run -p chatterino-twitch --example fake_twitch
CHATTERINO_IRC_URL=ws://127.0.0.1:6680 cargo run -p chatterino-app -- demo
```
