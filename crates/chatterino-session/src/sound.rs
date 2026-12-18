//! Sound playback for highlights.
//!
//! Ported from `controllers/sound/MiniaudioBackend.cpp` and
//! `NullBackend.cpp`: a thread owns the audio device, the built-in sounds
//! are decoded from memory, custom sounds are played from their file, and
//! the device is released 30 seconds after the last sound unless
//! "keep engine alive" is on.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use chatterino_core::highlights::{DefaultSound, Sound};
use chatterino_settings::enums::SoundBackend;

/// `STOP_AFTER_DURATION`.
const STOP_AFTER: Duration = Duration::from_secs(30);

/// The built-in sounds, embedded like the C++ `qrc:/sounds/*` resources.
fn default_sound_data(sound: &DefaultSound) -> &'static [u8] {
    macro_rules! sounds {
        ($($file:literal),*) => {
            match sound.file {
                $($file => include_bytes!(concat!("../../../resources/sounds/", $file)),)*
                _ => &[],
            }
        };
    }
    sounds!(
        "ping2.wav",
        "sadiquecat-c4-harmonic.wav",
        "cat-fox_alex-8bit-fx-jump-3.wav",
        "yfjesse-notification.wav"
    )
}

/// `QUrl::toLocalFile` for the `file:` URLs custom sounds are saved as.
/// Anything else is taken as a path.
pub fn local_file(url: &str) -> PathBuf {
    let Some(rest) = url
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("file:"))
        .map(|_| &url[5..])
    else {
        return PathBuf::from(url);
    };
    let rest = rest.strip_prefix("//").map_or(rest, |r| {
        // `file://host/path`: only an empty host or localhost is local.
        let slash = r.find('/').unwrap_or(r.len());
        if slash == 0 || r[..slash].eq_ignore_ascii_case("localhost") {
            &r[slash..]
        } else {
            r
        }
    });
    let decoded = percent_decode(rest);
    // `/C:/sounds/ping.wav` is `C:/sounds/ping.wav` on Windows.
    let b = decoded.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return PathBuf::from(&decoded[1..]);
    }
    PathBuf::from(decoded)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

static CONTROLLER: OnceLock<SoundController> = OnceLock::new();

/// `Application::initialize`: starts the backend picked in the settings.
/// Like C++, changing the backend takes a restart.
pub fn init(backend: SoundBackend, keep_engine_alive: bool) {
    CONTROLLER.get_or_init(|| SoundController::new(backend, keep_engine_alive));
}

/// `getApp()->getSound()->play(..)`.
pub fn play(sound: &Sound) {
    if let Some(c) = CONTROLLER.get() {
        c.play(sound);
    }
}

/// `ISoundController`: `play` posts to the audio thread; with the Null
/// backend nothing plays.
pub struct SoundController {
    tx: Option<mpsc::Sender<Sound>>,
}

impl SoundController {
    pub fn new(backend: SoundBackend, keep_engine_alive: bool) -> Self {
        let tx = match backend {
            SoundBackend::Null => {
                tracing::info!(target: "chatterino::sound", "Initializing null sound backend");
                None
            }
            SoundBackend::Miniaudio => {
                tracing::info!(target: "chatterino::sound", "Initializing sound backend");
                let (tx, rx) = mpsc::channel();
                let spawned = std::thread::Builder::new()
                    .name("C2Sound".into())
                    .spawn(move || audio_thread(&rx, keep_engine_alive));
                match spawned {
                    Ok(_) => Some(tx),
                    Err(e) => {
                        tracing::warn!(target: "chatterino::sound", "Can't start the audio thread: {e}");
                        None
                    }
                }
            }
        };
        Self { tx }
    }

    pub fn play(&self, sound: &Sound) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(sound.clone());
        }
    }
}

fn audio_thread(rx: &mpsc::Receiver<Sound>, keep_engine_alive: bool) {
    let mut device: Option<rodio::MixerDeviceSink> = None;
    loop {
        let sound = if device.is_some() && !keep_engine_alive {
            match rx.recv_timeout(STOP_AFTER) {
                Ok(s) => s,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // ma_engine_stop
                    device = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(s) => s,
                Err(_) => return,
            }
        };
        if device.is_none() {
            match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(mut d) => {
                    d.log_on_drop(false);
                    device = Some(d);
                }
                Err(e) => {
                    tracing::warn!(target: "chatterino::sound", "Error starting engine: {e}");
                    continue;
                }
            }
        }
        let Some(device) = &device else {
            continue;
        };
        let result = match &sound {
            Sound::Default(d) => rodio::Decoder::new(Cursor::new(default_sound_data(d)))
                .map(|source| device.mixer().add(source)),
            Sound::Custom(url) => {
                let path = local_file(url);
                match std::fs::File::open(&path) {
                    Ok(file) => rodio::Decoder::new(std::io::BufReader::new(file))
                        .map(|source| device.mixer().add(source)),
                    Err(e) => {
                        tracing::warn!(target: "chatterino::sound", "Failed to play sound {url} {}: {e}", path.display());
                        continue;
                    }
                }
            }
        };
        if let Err(e) = result {
            tracing::warn!(target: "chatterino::sound", "Failed to play sound {sound:?}: {e}");
        }
    }
}

/// Every built-in sound, so tests can check they are embedded.
#[cfg(test)]
fn all_default_sounds() -> impl Iterator<Item = &'static [u8]> {
    chatterino_core::highlights::DEFAULT_SOUNDS
        .iter()
        .map(default_sound_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_file_urls() {
        assert_eq!(
            local_file("file:///C:/Users/me/My%20Sounds/ping.wav"),
            PathBuf::from("C:/Users/me/My Sounds/ping.wav")
        );
        assert_eq!(
            local_file("file:///home/me/ping.wav"),
            PathBuf::from("/home/me/ping.wav")
        );
        assert_eq!(
            local_file("file://localhost/x.wav"),
            PathBuf::from("/x.wav")
        );
        assert_eq!(local_file("D:\\ping.wav"), PathBuf::from("D:\\ping.wav"));
    }

    #[test]
    fn playing_without_a_device_does_not_panic() {
        let c = SoundController::new(SoundBackend::Miniaudio, false);
        c.play(&Sound::Default(
            &chatterino_core::highlights::DEFAULT_SOUNDS[0],
        ));
        c.play(&Sound::Custom("file:///does/not/exist.wav".into()));
        std::thread::sleep(Duration::from_millis(300));
        SoundController::new(SoundBackend::Null, false).play(&Sound::Custom(String::new()));
    }

    #[test]
    fn built_in_sounds_are_embedded_and_decode() {
        for data in all_default_sounds() {
            assert!(data.starts_with(b"RIFF"));
            assert!(rodio::Decoder::new(Cursor::new(data)).is_ok());
        }
    }
}
