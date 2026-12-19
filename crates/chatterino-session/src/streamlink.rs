//! Opening streams in Streamlink (`util/StreamLink.cpp`), without the
//! popups: each renderer shows `QualityPopup` and `StreamLinkErrorPopup`
//! for the [`Popup`]s that [`poll`] hands it.
//!
//! Anything (a menu, a toast click on another thread, a command) asks
//! with [`request`]; the UI picks requests up with [`poll`], says so in
//! the selected split, and Streamlink runs on a thread of its own. What
//! Streamlink answers comes back the same way.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use chatterino_core::streamlink::{self as core, PreferredQuality};
use chatterino_settings::enums::StreamLinkPreferredQuality;
use chatterino_settings::{Settings, keys};

use crate::Repaint;

/// What the threads and other windows hand to the UI.
enum Event {
    /// `openStreamlinkForChannelOrUrl(channel_or_url, prefix)`.
    Open {
        target: String,
        prefix: String,
    },
    Popup(Popup),
}

/// A popup for the UI to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Popup {
    /// The qualities to pick from (`QualityPopup::showDialog`); the
    /// chosen one goes to [`open_with_quality`].
    Qualities { url: String, options: Vec<String> },
    /// `StreamLinkErrorPopup::showError`.
    Error { url: String, output: String },
    /// `showStreamlinkNotFoundError`: [`not_found_message`].
    NotFound { use_custom_path: bool },
}

/// The text of [`Popup::NotFound`].
pub fn not_found_message(use_custom_path: bool) -> &'static str {
    core::not_found_message(use_custom_path)
}

/// What [`poll`] found.
#[derive(Debug, Default)]
pub struct Polled {
    /// System messages for the selected split.
    pub messages: Vec<String>,
    pub popups: Vec<Popup>,
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static WAKE: OnceLock<Repaint> = OnceLock::new();

fn push(event: Event) {
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(event);
    if let Some(wake) = WAKE.get() {
        wake.request_repaint();
    }
}

fn push_popup(popup: Popup) {
    push(Event::Popup(popup));
}

/// Lets other threads wake the UI when they hand something over.
pub fn start(repaint: &Repaint) {
    let _ = WAKE.set(repaint.clone());
}

/// `openStreamlinkForChannelOrUrl(channel_or_url)` for a Twitch channel
/// or any link. Callable from any thread.
pub fn request(channel_or_url: &str) {
    push(Event::Open {
        target: channel_or_url.to_owned(),
        prefix: core::TWITCH_PREFIX.to_owned(),
    });
}

/// Handles what was asked for since the last call: starts Streamlink for
/// each request and returns what the UI should show.
pub fn poll(settings: &Settings) -> Polled {
    let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()));
    let mut polled = Polled::default();
    for event in events {
        match event {
            Event::Open { target, prefix } => {
                polled.messages.push(core::opening_message(&target));
                let options = Options::from_settings(settings);
                let url = core::url_for(&target, &prefix);
                match core::preferred_quality_args(options.quality) {
                    None => query_qualities(options, url),
                    Some((quality, extra)) => open(options, url, quality.to_owned(), extra),
                }
            }
            Event::Popup(popup) => polled.popups.push(popup),
        }
    }
    polled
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
                push_popup(Popup::NotFound {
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
            push_popup(Popup::Error {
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
            Some(options) => push_popup(Popup::Qualities { url, options }),
            None => push_popup(Popup::Error {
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

/// `QualityPopup::okButtonClicked`: `openStreamlink(url, quality)`.
pub fn open_with_quality(settings: &Settings, url: &str, quality: &str) {
    open(
        Options::from_settings(settings),
        url.to_owned(),
        quality.to_owned(),
        Vec::new(),
    );
}
