//! The About page.
//!
//! Ported from `widgets/settingspages/AboutPage.cpp` and the version
//! strings of `common/Version.cpp`. The licenses group lists what this Rust
//! build ships instead of the C++ libraries (Qt, Boost, ...), which it
//! doesn't use; icons, emoji data and Unicode data are shared.

use std::sync::OnceLock;

use eframe::egui;

use super::view::{self, PageContext};

include!(concat!(env!("OUT_DIR"), "/avatars.rs"));

const LOGO: &[u8] = include_bytes!("../../../../resources/settings/aboutlogo.png");
const CONTRIBUTORS: &str = include_str!("../../../../resources/contributors.txt");
/// `PIXMAP_WIDTH`.
const PIXMAP_WIDTH: f32 = 500.0;

const LINK_CHATTERINO_WIKI: &str = "https://wiki.chatterino.com";
const LINK_CHATTERINO_FEATURES: &str = "https://chatterino.com/#features";
const LINK_CHATTERINO_DISCORD: &str = "https://discord.gg/7Y5AYhAK4z";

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
const ATTRIBUTIONS: &[&str] = &[
    "Twemoji emojis provided by <a href=\"https://github.com/twitter/twemoji\">Twitter's Twemoji</a>",
    "Facebook emojis provided by <a href=\"https://facebook.com\">Facebook</a>",
    "Apple emojis provided by <a href=\"https://apple.com\">Apple</a>",
    "Google emojis provided by <a href=\"https://google.com\">Google</a>",
    "Emoji datasource provided by <a href=\"https://www.iamcal.com/\">Cal Henderson</a> (<a href=\"https://github.com/iamcal/emoji-data/blob/master/LICENSE\">show license</a>)",
    "<a href=\"https://freesound.org/people/Sadiquecat/sounds/865918/\">Sadiquecat C4 Harmonic</a> by <a href=\"https://freesound.org/people/Sadiquecat/\">freesound.org/people/Sadiquecat</a>",
    "<a href=\"https://freesound.org/people/CAT-FOX_ALEX/sounds/859006/\">CAT-FOX_Alex FX-Jump 3</a> by <a href=\"https://freesound.org/people/CAT-FOX_ALEX/\">freesound.org/people/CAT-FOX_ALEX</a>",
    "<a href=\"https://freesound.org/people/yfjesse/sounds/235911/\">Notification Sound</a> by <a href=\"https://freesound.org/people/yfjesse/\">freesound.org/people/yfjesse</a>",
];

/// `Version::buildString`: "Chatterino 0.1.0 (commit abc1234) built with
/// rustc 1.x".
pub fn build_string() -> String {
    let mut s = format!("Chatterino Rust {}", env!("CARGO_PKG_VERSION"));
    if cfg!(debug_assertions) {
        s.push_str(" DEBUG");
    }
    let hash = env!("CHATTERINO_GIT_HASH");
    s.push_str(&format!(
        " (commit <a href=\"https://github.com/svnday/Chatterino7_RustRebuild/commit/{hash}\">{hash}</a>"
    ));
    s.push_str(if env!("CHATTERINO_GIT_MODIFIED") == "1" {
        " modified)"
    } else {
        ")"
    });
    s.push_str(" built with ");
    s.push_str(env!("CHATTERINO_RUSTC_VERSION"));
    s
}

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
        std::process::Command::new(cmd)
            .args(args)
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

fn avatar_bytes(file: Option<&str>) -> (&'static str, &'static [u8]) {
    let find = |f: &str| AVATARS.iter().find(|(n, _)| *n == f).copied();
    file.and_then(find)
        .or_else(|| find("anon.png"))
        .unwrap_or(("anon.png", &[]))
}

#[derive(Default)]
pub struct AboutPage {
    /// The license shown in a window ("show license").
    license: Option<usize>,
}

impl AboutPage {
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &PageContext) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                ui.add(
                    egui::Image::from_bytes("bytes://settings/aboutlogo.png", LOGO)
                        .max_width(PIXMAP_WIDTH),
                );

                group(ui, "Version", |ui| {
                    let mut s = format!("{}\n{}", build_string(), running_string());
                    if let Some(dir) = &ctx.settings_dir {
                        let dir = dir.display().to_string();
                        s.push_str(&format!(
                            "\n\nYour settings directory is located at <a href=\"file:///{}\">{dir}</a>.",
                            dir.trim_start_matches('/').replace('\\', "/")
                        ));
                    }
                    for line in s.split('\n') {
                        view::rich_label(ui, line, egui::Color32::WHITE);
                    }
                                    // Not in C++ (it only has the tab bar button): the
                    // updater's state, and a way to look again.
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let snap = crate::updates::snapshot();
                        let text = crate::updates::status_text(&snap);
                        if !text.is_empty() {
                            ui.label(text.replace("\n\n", " "));
                        }
                        if snap.status == crate::updates::Status::UpdateAvailable {
                            if ui.link("Install").clicked() {
                                crate::updates::install();
                            }
                        } else if !matches!(
                            snap.status,
                            crate::updates::Status::Searching | crate::updates::Status::Downloading
                        ) && ui.link("Check for updates").clicked()
                        {
                            crate::updates::recheck();
                        }
                    });
                });

                group(ui, "About Chatterino...", |ui| {
                    for line in [
                        format!("Chatterino Wiki can be found <a href=\"{LINK_CHATTERINO_WIKI}\">here</a>"),
                        format!("All about Chatterino's <a href=\"{LINK_CHATTERINO_FEATURES}\">features</a>"),
                        format!("Join the official Chatterino <a href=\"{LINK_CHATTERINO_DISCORD}\">Discord</a>"),
                    ] {
                        view::rich_label(ui, &line, egui::Color32::WHITE);
                    }
                });

                group(ui, "Open source software used...", |ui| {
                    egui::Grid::new("about-licenses").show(ui, |ui| {
                        for (i, (name, website, _)) in LICENSES.iter().enumerate() {
                            ui.hyperlink_to(*name, *website);
                            if ui.link("show license").clicked() {
                                self.license = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                });

                group(ui, "Attributions...", |ui| {
                    for line in ATTRIBUTIONS {
                        view::rich_label(ui, line, egui::Color32::WHITE);
                    }
                });

                group(ui, "People", |ui| {
                    // FlowLayout: boxes wrap; a header starts a new line.
                    let mut row: Vec<(&str, &str, Option<&str>)> = Vec::new();
                    let flush = |ui: &mut egui::Ui, row: &mut Vec<(&str, &str, Option<&str>)>| {
                        if row.is_empty() {
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            for (name, url, avatar) in row.drain(..) {
                                person(ui, name, url, avatar);
                            }
                        });
                    };
                    for c in contributors(CONTRIBUTORS) {
                        match c {
                            Contributor::Header(h) => {
                                flush(ui, &mut row);
                                ui.add_space(20.0);
                                ui.label(egui::RichText::new(h).size(26.0).strong());
                                ui.add_space(8.0);
                            }
                            Contributor::Person { name, url, avatar } => {
                                row.push((name, url, avatar));
                            }
                        }
                    }
                    flush(ui, &mut row);
                });
            });

        if let Some(i) = self.license {
            let (name, _, text) = LICENSES[i];
            let mut open = true;
            egui::Window::new(format!("Chatterino - License for {name}"))
                .id(egui::Id::unique("about-license"))
                .open(&mut open)
                .default_size([500.0, 400.0])
                .show(ui.ctx(), |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let mut text = text;
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace),
                        );
                    });
                });
            if !open {
                self.license = None;
            }
        }
    }
}

/// A `QGroupBox`.
fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(title).color(egui::Color32::WHITE));
    egui::Frame::group(ui.style())
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// One contributor: a 64x64 avatar above the linked name.
fn person(ui: &mut egui::Ui, name: &str, url: &str, avatar: Option<&str>) {
    ui.allocate_ui(egui::vec2(100.0, 90.0), |ui| {
        ui.vertical_centered(|ui| {
            let (file, bytes) = avatar_bytes(avatar);
            ui.add(
                egui::Image::from_bytes(format!("bytes://avatars/{file}"), bytes)
                    .fit_to_exact_size(egui::vec2(64.0, 64.0)),
            );
            ui.hyperlink_to(name, url).on_hover_text(url);
        });
    });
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
        // Every named avatar is embedded.
        for c in &list {
            if let Contributor::Person {
                avatar: Some(a), ..
            } = c
            {
                assert!(AVATARS.iter().any(|(n, _)| n == a), "missing avatar {a}");
            }
        }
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

    #[test]
    fn build_string_names_commit() {
        assert!(build_string().starts_with("Chatterino Rust "));
        assert!(build_string().contains("(commit <a href="));
        assert!(running_string().starts_with("Running on "));
    }
}
