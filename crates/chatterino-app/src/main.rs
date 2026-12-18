//! Chatterino, rebuilt in Rust with egui.
//!
//! ```sh
//! cargo run -p chatterino-app
//! ```
//!
//! Channel names given as arguments are opened as tabs. Log in from the
//! account button in the top right; the token is kept in the OS keychain.
//! `TWITCH_LOGIN`/`TWITCH_TOKEN`, if set, override the saved account.
//! `CHATTERINO_IRC_URL` points the app at another server, such as the
//! offline fake from `cargo run -p chatterino-twitch --example fake_twitch`.
//! `CHATTERINO_LOG_TO_FILE=<path>` also writes the log to that file, which
//! is the only way to see it from a release build on Windows (no console).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod app;
mod chat_view;
mod chatter_list;
mod clipboard_keys;
mod crash;
mod emote_popup;
mod emotes;
mod followed_channels;
mod fonts;
mod image_uploader;
mod images;
mod link_info;
mod popup_viewport;
mod quick_switcher;
mod reply_thread_popup;
mod search_popup;
mod selection;
mod settings_dialog;
mod sound;
mod split_input;
mod streamer_mode;
mod streamlink;
mod toasts;
mod twitch_services;
mod user_card;
mod user_notes;
mod window_hotkeys;

/// `FileLogger`: the file named by `CHATTERINO_LOG_TO_FILE`
/// (`env::LOG_TO_FILE`), truncated at start.
const LOG_TO_FILE: &str = "CHATTERINO_LOG_TO_FILE";

fn init_logging() {
    use tracing_subscriber::prelude::*;
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "chatterino_twitch=warn,chatterino=warn".into())
    };
    let file = std::env::var_os(LOG_TO_FILE)
        .filter(|p| !p.is_empty())
        .and_then(|path| match std::fs::File::create(&path) {
            Ok(file) => Some(file),
            Err(err) => {
                eprintln!(
                    "Unable to open log file {}. Error reported by the system was: {err}",
                    std::path::Path::new(&path).display()
                );
                None
            }
        });
    let file_layer = file.map(|file| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .with_filter(filter())
    });
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .with(file_layer)
        .init();
}

fn main() -> eframe::Result {
    init_logging();
    let paths = chatterino_core::paths::Paths::new(None).ok();
    if let Some(paths) = &paths {
        crash::install(paths.crashdumps.clone());
        let crashes = paths.crashdumps.clone();
        // `clearCrashes`, a minute after start.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(60));
            crash::clear_old_reports(&crashes);
        });
    }

    // Networking runs on a tokio runtime in the background; egui owns the
    // main thread.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .thread_name("chatterino-net")
        .build()
        .expect("failed to start the network runtime");
    let handle = runtime.handle().clone();
    let mut extra_channels: Vec<String> = std::env::args().skip(1).collect();
    let crash_recovery = extra_channels
        .iter()
        .any(|a| a == crash::CRASH_RECOVERY_ARG);
    extra_channels.retain(|a| a != crash::CRASH_RECOVERY_ARG);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Chatterino")
            .with_inner_size([420.0, 640.0])
            .with_min_inner_size([240.0, 200.0])
            .with_app_id("chatterino")
            .with_icon(window_icon()),
        // `clipboard_keys::ClipboardKeys` handles Ctrl+X/C/V instead.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        "Chatterino",
        options,
        Box::new(move |cc| {
            let mut app = app::ChatterinoApp::new(cc, handle, &extra_channels);
            if crash_recovery && let Some(paths) = &paths {
                app.crash_dialog = Some(crash::LastRunCrashDialog::new(&paths.crashdumps));
            }
            Ok(Box::new(app))
        }),
    )
}

/// The window and taskbar icon, `resources/icon.png`, decoded once.
pub(crate) fn window_icon() -> std::sync::Arc<eframe::egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<eframe::egui::IconData>> =
        std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let png = include_bytes!("../../../resources/icon.png");
        let icon = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .map(|i| i.into_rgba8())
            .map(|i| eframe::egui::IconData {
                width: i.width(),
                height: i.height(),
                rgba: i.into_raw(),
            })
            .unwrap_or_default();
        std::sync::Arc::new(icon)
    })
    .clone()
}
