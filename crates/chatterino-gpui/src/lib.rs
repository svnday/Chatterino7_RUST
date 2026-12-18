//! The experimental GPUI renderer.
//!
//! Chosen with "Renderer" in the settings (restart to apply). It draws
//! the main window's tabs, their splits and the chat from the same
//! [`chatterino_session::Session`] the egui app uses. What isn't ported
//! yet (typing, settings, popups, emote images) needs the egui renderer;
//! "Switch to egui" in the tab bar restarts into it.

mod edit;
mod images;
mod input;
mod message;
mod wake;
mod window;

use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use tokio::runtime::Handle;

/// The environment variable that overrides the "Renderer" setting:
/// `egui` or `gpui`.
pub const RENDERER_ENV: &str = "CHATTERINO_RENDERER";

/// Runs the app with the GPUI renderer until its window closes.
/// `on_started` is called once the window is open. Returns `false`
/// without having shown anything when GPUI can't start here.
pub fn run(
    runtime: Handle,
    extra_channels: Vec<String>,
    on_started: impl FnOnce() + 'static,
) -> bool {
    let Some(platform) = platform() else {
        tracing::error!("the GPUI renderer isn't available on this system");
        return false;
    };
    gpui::Application::with_platform(platform).run(move |cx: &mut App| {
        input::bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(420.0), px(640.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(240.0), px(200.0))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Chatterino (GPUI)".into()),
                ..Default::default()
            }),
            app_id: Some("chatterino".to_owned()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| window::ChatWindow::new(runtime, &extra_channels, cx))
        });
        cx.activate(true);
        cx.spawn(async move |cx| match opened.await {
            Ok(_) => on_started(),
            Err(err) => {
                tracing::error!("could not open the GPUI window: {err:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    true
}

/// GPUI's backend for this system.
fn platform() -> Option<std::rc::Rc<dyn gpui::Platform>> {
    #[cfg(windows)]
    {
        match gpui_platform_windows::WindowsPlatform::new(false) {
            Ok(platform) => Some(std::rc::Rc::new(platform)),
            Err(err) => {
                tracing::error!("could not start GPUI: {err:#}");
                None
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        Some(gpui_platform_linux::current_platform(false))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}
