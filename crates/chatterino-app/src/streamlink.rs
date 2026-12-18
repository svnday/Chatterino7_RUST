//! Opening streams in Streamlink (`util/StreamLink.cpp`), with the
//! quality popup (`QualityPopup`) and the error popup
//! (`StreamLinkErrorPopup`).
//!
//! Anything (a menu, a toast click on another thread, the followed
//! channels window) asks with [`request`]; the app picks requests up each
//! frame in [`Streamlink::show`], says so in the selected split and runs
//! Streamlink on a thread of its own. What Streamlink answers comes back
//! the same way.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use chatterino_core::streamlink::{self as core, PreferredQuality};
use chatterino_settings::enums::StreamLinkPreferredQuality;
use chatterino_settings::{Settings, keys};
use eframe::egui;

/// What the threads and other windows hand to the UI.
enum Event {
    /// `openStreamlinkForChannelOrUrl(channel_or_url, prefix)`.
    Open { target: String, prefix: String },
    /// The qualities to pick from (`QualityPopup::showDialog`).
    Qualities { url: String, options: Vec<String> },
    /// `StreamLinkErrorPopup::showError`.
    Error { url: String, output: String },
    /// `showStreamlinkNotFoundError`.
    NotFound { use_custom_path: bool },
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static CTX: OnceLock<egui::Context> = OnceLock::new();

fn push(event: Event) {
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(event);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Lets other threads wake the UI when they hand something over.
pub fn start(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

/// `openStreamlinkForChannelOrUrl(channel_or_url)` for a Twitch channel
/// or any link. Callable from any thread.
pub fn request(channel_or_url: &str) {
    push(Event::Open {
        target: channel_or_url.to_owned(),
        prefix: core::TWITCH_PREFIX.to_owned(),
    });
}

/// The Streamlink settings, read when a stream is opened.
#[derive(Debug, Clone)]
struct Options {
    use_custom_path: bool,
    path: String,
    quality: PreferredQuality,
    extra_options: String,
}

impl Options {
    fn from_settings(settings: &Settings) -> Self {
        use StreamLinkPreferredQuality as S;
        Self {
            use_custom_path: settings.get(&keys::STREAMLINK_USE_CUSTOM_PATH),
            path: settings.get(&keys::STREAMLINK_PATH),
            quality: match settings.get(&keys::PREFERRED_QUALITY) {
                S::Choose => PreferredQuality::Choose,
                S::Source => PreferredQuality::Source,
                S::High => PreferredQuality::High,
                S::Medium => PreferredQuality::Medium,
                S::Low => PreferredQuality::Low,
                S::AudioOnly => PreferredQuality::AudioOnly,
            },
            extra_options: settings.get(&keys::STREAMLINK_OPTS),
        }
    }

    /// `createStreamlinkProcess`.
    fn command(&self, args: &[String]) -> Command {
        let mut command = Command::new(core::binary_path(self.use_custom_path, &self.path));
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // A GUI process's QProcess starts console programs without a
        // console window.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }

    /// Runs Streamlink to the end: its stdout, its whole output (stdout,
    /// then stderr; C++ merges the two) and whether it exited with 0.
    /// `None` when it couldn't be started.
    fn run(&self, args: &[String]) -> Option<Output> {
        let mut child = match self.command(args).spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::warn!(%err, "could not start streamlink");
                push(Event::NotFound {
                    use_custom_path: self.use_custom_path,
                });
                return None;
            }
        };
        // Read stderr beside stdout so neither pipe fills up.
        let stderr = child.stderr.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        });
        let mut out = Vec::new();
        if let Some(mut pipe) = child.stdout.take() {
            let _ = pipe.read_to_end(&mut out);
        }
        let err = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
        let success = match child.wait() {
            Ok(status) => status.success(),
            Err(err) => {
                tracing::warn!(%err, "streamlink failed");
                false
            }
        };
        let stdout = String::from_utf8_lossy(&out).into_owned();
        let mut all = stdout.clone();
        let err = String::from_utf8_lossy(&err);
        if !err.trim().is_empty() {
            if !all.is_empty() && !all.ends_with('\n') {
                all.push('\n');
            }
            all.push_str(&err);
        }
        Some(Output {
            stdout,
            all,
            success,
        })
    }
}

/// What a finished Streamlink printed.
struct Output {
    stdout: String,
    all: String,
    success: bool,
}

/// `openStreamlink`: plays `url` at `quality`; a failure shows its output.
fn open(options: Options, url: String, quality: String, extra: Vec<String>) {
    let args = core::launch_args(&url, &quality, &extra, &options.extra_options);
    spawn(move || {
        if let Some(output) = options.run(&args).filter(|o| !o.success) {
            push(Event::Error {
                url,
                output: output.all,
            });
        }
    });
}

/// `getStreamQualities`: asks Streamlink which qualities `url` has.
fn query_qualities(options: Options, url: String) {
    spawn(move || {
        let Some(output) = options.run(&core::quality_query_args(&url)) else {
            return;
        };
        if !output.success {
            tracing::warn!("streamlink exited with an error listing qualities");
        }
        // The list is the last line of stdout; a warning on stderr (C++
        // reads both as one) mustn't hide it.
        match core::parse_qualities(&output.stdout).or_else(|| core::parse_qualities(&output.all)) {
            Some(options) => push(Event::Qualities { url, options }),
            None => push(Event::Error {
                url,
                output: output.all,
            }),
        }
    });
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    if let Err(err) = std::thread::Builder::new()
        .name("streamlink".into())
        .spawn(f)
    {
        tracing::warn!(%err, "could not start the streamlink thread");
    }
}

/// `QualityPopup`.
struct QualityPopup {
    id: u64,
    url: String,
    options: Vec<String>,
    selected: usize,
}

/// `StreamLinkErrorPopup`, or the "not found" error message.
struct ErrorPopup {
    id: u64,
    title: &'static str,
    heading: Option<String>,
    text: String,
}

/// The Streamlink popups.
#[derive(Default)]
pub struct Streamlink {
    qualities: Vec<QualityPopup>,
    errors: Vec<ErrorPopup>,
    next_id: u64,
}

impl Streamlink {
    /// Handles what was asked for since the last frame and shows the
    /// popups. Returns the system messages to add to the selected split.
    pub fn show(&mut self, ctx: &egui::Context, settings: &Settings) -> Vec<String> {
        let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()));
        let mut messages = Vec::new();
        for event in events {
            self.next_id += 1;
            let id = self.next_id;
            match event {
                Event::Open { target, prefix } => {
                    messages.push(core::opening_message(&target));
                    let options = Options::from_settings(settings);
                    let url = core::url_for(&target, &prefix);
                    match core::preferred_quality_args(options.quality) {
                        None => query_qualities(options, url),
                        Some((quality, extra)) => open(options, url, quality.to_owned(), extra),
                    }
                }
                Event::Qualities { url, options } => self.qualities.push(QualityPopup {
                    id,
                    url,
                    options,
                    selected: 0,
                }),
                Event::Error { url, output } => self.errors.push(ErrorPopup {
                    id,
                    title: "Chatterino - streamlink error",
                    heading: Some(format!(
                        "Streamlink encountered an error while opening {url}"
                    )),
                    text: output,
                }),
                Event::NotFound { use_custom_path } => {
                    // `QErrorMessage` is one window that is reused.
                    self.errors.retain(|e| e.heading.is_some());
                    self.errors.push(ErrorPopup {
                        id,
                        title: "Chatterino - streamlink not found",
                        heading: None,
                        text: core::not_found_message(use_custom_path).to_owned(),
                    });
                }
            }
        }
        self.qualities_ui(ctx, settings);
        self.errors_ui(ctx);
        messages
    }

    fn qualities_ui(&mut self, ctx: &egui::Context, settings: &Settings) {
        let keys_for = keyboard_target(ctx, self.qualities.last().map(|p| p.id));
        self.qualities.retain_mut(|popup| {
            let mut open = true;
            let mut choose = false;
            let mut close = false;
            egui::Window::new("Chatterino - select stream quality")
                .id(egui::Id::unique(("streamlink-quality", popup.id)))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let current = popup
                        .options
                        .get(popup.selected)
                        .cloned()
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt(("streamlink-quality-combo", popup.id))
                        .selected_text(current)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for (i, option) in popup.options.iter().enumerate() {
                                ui.selectable_value(&mut popup.selected, i, option);
                            }
                        });
                    ui.horizontal(|ui| {
                        choose |= ui.button("OK").clicked();
                        close |= ui.button("Cancel").clicked();
                    });
                    // `handleEnter` / `handleEscape`, for the newest
                    // popup while no text field has the keyboard.
                    if keys_for == Some(popup.id) {
                        // Consumed, so one press acts on one popup.
                        ui.input_mut(|i| {
                            choose |= i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                            close |= i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                        });
                    }
                });
            if choose && let Some(quality) = popup.options.get(popup.selected) {
                open_with_quality(settings, &popup.url, quality);
                close = true;
            }
            open && !close
        });
    }

    fn errors_ui(&mut self, ctx: &egui::Context) {
        let keys_for = keyboard_target(ctx, self.errors.last().map(|p| p.id));
        self.errors.retain_mut(|popup| {
            let mut open = true;
            let mut close = false;
            egui::Window::new(popup.title)
                .id(egui::Id::unique(("streamlink-error", popup.id)))
                .open(&mut open)
                .collapsible(false)
                .default_width(500.0)
                .show(ctx, |ui| {
                    if let Some(heading) = &popup.heading {
                        ui.label(egui::RichText::new(heading).strong());
                        egui::ScrollArea::both().max_height(300.0).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut popup.text.as_str())
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    } else {
                        ui.label(&popup.text);
                    }
                    close |= ui.button("OK").clicked();
                    if keys_for == Some(popup.id) {
                        ui.input_mut(|i| {
                            close |= i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                | i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                        });
                    }
                });
            open && !close
        });
    }
}

/// The popup that Enter and Escape go to: the newest, unless a text
/// field (the split input, say) has the keyboard.
fn keyboard_target(ctx: &egui::Context, newest: Option<u64>) -> Option<u64> {
    newest.filter(|_| ctx.memory(|m| m.focused().is_none()))
}

/// `QualityPopup::okButtonClicked`: `openStreamlink(url, quality)`.
fn open_with_quality(settings: &Settings, url: &str, quality: &str) {
    open(
        Options::from_settings(settings),
        url.to_owned(),
        quality.to_owned(),
        Vec::new(),
    );
}
