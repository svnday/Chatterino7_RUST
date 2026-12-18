<img src="resources/icon.png" alt="Chatterino Rust logo" width="96" align="right">

# Chatterino Rust

A Twitch chat client for Windows, rebuilt in Rust from
[Chatterino 2](https://github.com/Chatterino/chatterino2) and its
[Chatterino7](https://github.com/SevenTV/chatterino7) fork. It aims to work
and look like Chatterino7 while using far less memory and CPU, even with many
channels and long scrollback.

It is a port, not a reimagining: each feature was built by reading the C++
code that implements it and reproducing its behavior. `PARITY.md` lists every
feature with the C++ files it came from.

## Features

- Tabs, splits and popup windows with Chatterino's layout and hotkeys
- Twitch, BTTV, FFZ and 7TV emotes and badges, including 7TV name paints,
  personal emotes and animated avatars
- Highlights, ignores, filters, mentions and whispers
- Emote picker, tab completion, reply threads and chat commands
- User cards, user notes, pronouns and moderation tools
- Live notifications, chatter list, search, chat logging and themes

## Download

Windows builds of `master` are published as the
[nightly pre-release](https://github.com/svnday/Chatterino7_RustRebuild/releases/tag/nightly):

- **Installer**: run `Chatterino.Rust.Nightly.Installer.exe`. The build is not
  code-signed, so if SmartScreen says "Windows protected your PC", click
  **More info**, then **Run anyway**.
- **Portable**: extract `Chatterino.Rust.Nightly.Portable.zip` and run
  `chatterino.exe`. Settings stay in that folder.

The installed version keeps its settings in `%APPDATA%\Chatterino2-Rust`,
separate from C++ Chatterino.

## Building

Install [Rust](https://rustup.rs) (stable), then from the repository root:

```powershell
cargo run --release -p chatterino-app
```

Run the checks that CI runs:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

On Linux, the sound backend needs the ALSA headers (`libasound2-dev`).

## Layout

| Path              | What it holds                                              |
| ----------------- | ---------------------------------------------------------- |
| `crates/`         | The Cargo workspace: app, core, Twitch, Helix, settings    |
| `resources/`      | Images, sounds, themes, emoji and TLD data for the app     |
| `.CI/`            | Windows installer and portable zip packaging               |
| `docs/rust-port/` | Screenshots of the port                                    |
| `scripts/`        | Scripts that refresh the bundled emoji, TLD and badge data |
| `PARITY.md`       | Feature inventory against the C++ app                      |
| `RUST_ROADMAP.md` | How the port was planned and built                         |

The C++ source used as the reference was removed after parity. It stays in
git history: commit `c24d898` has it.

## Credits

Chatterino Rust is based on the work of the
[Chatterino 2](https://github.com/Chatterino/chatterino2) contributors and the
[Chatterino7](https://github.com/SevenTV/chatterino7) team. Its behavior,
resources (images, sounds, themes) and much of its design come from those
projects. The people who built Chatterino are listed in the app under
Settings, About.

## License

MIT, see [LICENSE](LICENSE). Third-party licenses are in `LICENSES/` and
`resources/licenses/`, and are shown in the app under Settings, About.
