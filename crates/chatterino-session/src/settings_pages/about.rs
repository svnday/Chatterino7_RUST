//! The About page's model.
//!
//! Ported from `widgets/settingspages/AboutPage.cpp` and the version
//! strings of `common/Version.cpp`. The licenses group lists what this Rust
//! build ships instead of the C++ libraries (Qt, Boost, ...), which it
//! doesn't use; icons, emoji data and Unicode data are shared.

use std::sync::OnceLock;

pub const LOGO: &[u8] = include_bytes!("../../../../resources/settings/aboutlogo.png");
pub const CONTRIBUTORS: &str = include_str!("../../../../resources/contributors.txt");
/// `PIXMAP_WIDTH`.
pub const PIXMAP_WIDTH: f32 = 500.0;

pub const LINK_CHATTERINO_WIKI: &str = "https://wiki.chatterino.com";
pub const LINK_CHATTERINO_FEATURES: &str = "https://chatterino.com/#features";
pub const LINK_CHATTERINO_DISCORD: &str = "https://discord.gg/7Y5AYhAK4z";

/// `(name, website, license text)` for "Open source software used...".
pub const LICENSES: &[(&str, &str, &str)] = &[
    (
        "egui / eframe",
        "https://github.com/emilk/egui",
        include_str!("../../../../resources/licenses/rust/egui.txt"),
    ),
    (
        "Tokio",
        "https://tokio.rs",
        include_str!("../../../../resources/licenses/rust/tokio.txt"),
    ),
    (
        "reqwest",
        "https://github.com/seanmonstar/reqwest",
        include_str!("../../../../resources/licenses/rust/reqwest.txt"),
    ),
    (
        "rustls",
        "https://github.com/rustls/rustls",
        include_str!("../../../../resources/licenses/rust/rustls.txt"),
    ),
    (
        "Serde",
        "https://serde.rs",
        include_str!("../../../../resources/licenses/rust/serde.txt"),
    ),
    (
        "image",
        "https://github.com/image-rs/image",
        include_str!("../../../../resources/licenses/rust/image.txt"),
    ),
    (
        "resvg",
        "https://github.com/linebender/resvg",
        include_str!("../../../../resources/licenses/rust/resvg.txt"),
    ),
    (
        "keyring",
        "https://github.com/open-source-cooperative/keyring-rs",
        include_str!("../../../../resources/licenses/rust/keyring.txt"),
    ),
    (
        "fancy-regex",
        "https://github.com/fancy-regex/fancy-regex",
        include_str!("../../../../resources/licenses/rust/fancy-regex.txt"),
    ),
    (
        "arboard",
        "https://github.com/1Password/arboard",
        include_str!("../../../../resources/licenses/rust/arboard.txt"),
    ),
    (
        "rfd",
        "https://github.com/PolyMeilex/rfd",
        include_str!("../../../../resources/licenses/rust/rfd.txt"),
    ),
    (
        "chrono",
        "https://github.com/chronotope/chrono",
        include_str!("../../../../resources/licenses/rust/chrono.txt"),
    ),
    (
        "tracing",
        "https://github.com/tokio-rs/tracing",
        include_str!("../../../../resources/licenses/rust/tracing.txt"),
    ),
    (
        "webbrowser",
        "https://github.com/amodm/webbrowser-rs",
        include_str!("../../../../resources/licenses/rust/webbrowser.txt"),
    ),
    (
        "Fluent icons",
        "https://github.com/microsoft/fluentui-system-icons",
        include_str!("../../../../resources/licenses/fluenticons.txt"),
    ),
    (
        "Unicode",
        "https://www.unicode.org/copyright.html",
        include_str!("../../../../resources/licenses/unicode.txt"),
    ),
];

/// The "Attributions..." group, verbatim.
pub const ATTRIBUTIONS: &[&str] = &[
    "Twemoji emojis provided by <a href=\"https://github.com/twitter/twemoji\">Twitter's Twemoji</a>",
    "Facebook emojis provided by <a href=\"https://facebook.com\">Facebook</a>",
    "Apple emojis provided by <a href=\"https://apple.com\">Apple</a>",
    "Google emojis provided by <a href=\"https://google.com\">Google</a>",
    "Emoji datasource provided by <a href=\"https://www.iamcal.com/\">Cal Henderson</a> (<a href=\"https://github.com/iamcal/emoji-data/blob/master/LICENSE\">show license</a>)",
    "<a href=\"https://freesound.org/people/Sadiquecat/sounds/865918/\">Sadiquecat C4 Harmonic</a> by <a href=\"https://freesound.org/people/Sadiquecat/\">freesound.org/people/Sadiquecat</a>",
    "<a href=\"https://freesound.org/people/CAT-FOX_ALEX/sounds/859006/\">CAT-FOX_Alex FX-Jump 3</a> by <a href=\"https://freesound.org/people/CAT-FOX_ALEX/\">freesound.org/people/CAT-FOX_ALEX</a>",
    "<a href=\"https://freesound.org/people/yfjesse/sounds/235911/\">Notification Sound</a> by <a href=\"https://freesound.org/people/yfjesse/\">freesound.org/people/yfjesse</a>",
];

/// `Version::runningString`: "Running on <OS>, kernel: <version>".
pub fn running_string() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| {
        let (os, kernel) = os_info();
        format!("Running on {os}, kernel: {kernel}")
    })
}

/// `QSysInfo::prettyProductName` and `kernelVersion`.
fn os_info() -> (String, String) {
    let run = |cmd: &str, args: &[&str]| {
        let mut command = std::process::Command::new(cmd);
        command.args(args);
        // No console window flashing up in the windowed release build.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        command
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    if cfg!(windows) {
        // "Microsoft Windows [Version 10.0.26100.2605]"
        let ver = run("cmd", &["/C", "ver"]);
        let kernel = ver
            .rsplit_once("Version ")
            .map(|(_, v)| v.trim_end_matches(']').to_owned())
            .unwrap_or_default();
        let build: u32 = kernel
            .split('.')
            .nth(2)
            .and_then(|b| b.parse().ok())
            .unwrap_or(0);
        let name = if build >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        let name = format!("{name} Version {kernel}");
        (name, kernel)
    } else if cfg!(target_os = "macos") {
        (
            format!("macOS {}", run("sw_vers", &["-productVersion"])),
            run("uname", &["-r"]),
        )
    } else {
        let pretty = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                    .map(|v| v.trim_matches('"').to_owned())
            })
            .unwrap_or_else(|| std::env::consts::OS.to_owned());
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        (pretty, kernel)
    }
}

/// A line of `contributors.txt`.
#[derive(Debug, PartialEq, Eq)]
pub enum Contributor<'a> {
    Header(&'a str),
    Person {
        name: &'a str,
        url: &'a str,
        /// The file under `resources/avatars`, if any.
        avatar: Option<&'a str>,
    },
}

/// Parses `contributors.txt` like the C++ loop: `#` comments and blank
/// lines skipped, `@header Name`, and `name | url | avatar` rows.
pub fn contributors(text: &str) -> Vec<Contributor<'_>> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("@header") {
            out.push(Contributor::Header(rest.trim()));
            continue;
        }
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() != 3 {
            tracing::warn!("Missing parts in line {line}");
            continue;
        }
        let avatar = parts[2].trim();
        out.push(Contributor::Person {
            name: parts[0].trim(),
            url: parts[1].trim(),
            avatar: (!avatar.is_empty())
                .then(|| avatar.strip_prefix(":/avatars/").unwrap_or(avatar)),
        });
    }
    out
}

/// A contributor's avatar: the file name and its bytes, `anon.png` when
/// it has none (empty when no avatars were embedded).
pub fn avatar_bytes(file: Option<&str>) -> (&'static str, &'static [u8]) {
    let avatars = build_info().map_or(&[][..], |b| b.avatars);
    let find = |f: &str| avatars.iter().find(|(n, _)| *n == f).copied();
    file.and_then(find)
        .or_else(|| find("anon.png"))
        .unwrap_or(("anon.png", &[]))
}

/// What only the app binary knows: its build string and the embedded
/// contributor avatars (both made by its build script).
pub struct BuildInfo {
    /// `Version::buildString`, with a commit link.
    pub build_string: String,
    /// `(file name, bytes)` of `resources/avatars`.
    pub avatars: &'static [(&'static str, &'static [u8])],
}

static BUILD_INFO: OnceLock<BuildInfo> = OnceLock::new();

/// Called once at startup, before either renderer opens.
pub fn set_build_info(info: BuildInfo) {
    let _ = BUILD_INFO.set(info);
}

pub fn build_info() -> Option<&'static BuildInfo> {
    BUILD_INFO.get()
}

/// The "Version" group's lines (rich text): build, OS and, when known,
/// the settings folder.
pub fn version_lines(settings_dir: Option<&std::path::Path>) -> Vec<String> {
    let mut s = format!(
        "{}\n{}",
        build_info().map_or("Rusterino", |b| b.build_string.as_str()),
        running_string()
    );
    if let Some(dir) = settings_dir {
        let dir = dir.display().to_string();
        s.push_str(&format!(
            "\n\nYour settings directory is located at <a href=\"file:///{}\">{dir}</a>.",
            dir.trim_start_matches('/').replace('\\', "/")
        ));
    }
    s.split('\n').map(str::to_owned).collect()
}

/// The "About Chatterino..." group's lines (rich text).
pub fn about_lines() -> [String; 3] {
    [
        format!("Chatterino Wiki can be found <a href=\"{LINK_CHATTERINO_WIKI}\">here</a>"),
        format!("All about Chatterino's <a href=\"{LINK_CHATTERINO_FEATURES}\">features</a>"),
        format!("Join the official Chatterino <a href=\"{LINK_CHATTERINO_DISCORD}\">Discord</a>"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contributors_file_parses() {
        let list = contributors(CONTRIBUTORS);
        assert_eq!(list[0], Contributor::Header("Maintainers"));
        assert_eq!(
            list[1],
            Contributor::Person {
                name: "fourtf",
                url: "https://fourtf.com",
                avatar: Some("fourtf.png"),
            }
        );
        assert_eq!(
            contributors("x | y\n@header  A \nn | u | "),
            vec![
                Contributor::Header("A"),
                Contributor::Person {
                    name: "n",
                    url: "u",
                    avatar: None
                }
            ]
        );
    }
}
