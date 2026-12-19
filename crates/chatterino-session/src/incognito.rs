//! `util/IncognitoBrowser.cpp`: opening links in the default browser's
//! private window (`openLinksIncognito`, `openStreamsIncognito`,
//! `searchIncognito`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static LINKS: AtomicBool = AtomicBool::new(false);
static STREAMS: AtomicBool = AtomicBool::new(true);
static SEARCH: AtomicBool = AtomicBool::new(false);

/// The private mode settings; the session sets them every frame.
pub fn set_options(links: bool, streams: bool, search: bool) {
    LINKS.store(links, Ordering::Relaxed);
    STREAMS.store(streams, Ordering::Relaxed);
    SEARCH.store(search, Ordering::Relaxed);
}

/// `getPrivateSwitch`: the flag that opens `browser` (a path or a name)
/// in a private window, or `None` for a browser we don't know.
pub fn private_switch(browser: &str) -> Option<&'static str> {
    const SWITCHES: [(&str, &str); 16] = [
        ("librewolf", "-private-window"),
        ("waterfox", "-private-window"),
        ("icecat", "-private-window"),
        ("zen", "-private-window"),
        ("chrome", "-incognito"),
        ("google chrome", "-incognito"),
        ("google chrome beta", "-incognito"),
        ("google chrome canary", "-incognito"),
        ("google-chrome-stable", "-incognito"),
        ("chromium", "-incognito"),
        ("vivaldi", "-incognito"),
        ("opera", "-incognito"),
        ("brave", "-incognito"),
        ("brave browser", "-incognito"),
        ("msedge", "-inprivate"),
        ("microsoft edge", "-inprivate"),
    ];
    // `QFileInfo::baseName`: the file name up to its first dot.
    let file = browser.rsplit(['/', '\\']).next().unwrap_or(browser);
    let base = file.split('.').next().unwrap_or(file).to_lowercase();
    SWITCHES
        .iter()
        .find(|(name, _)| *name == base)
        .map(|(_, switch)| *switch)
        // Every Mozilla build.
        .or_else(|| base.starts_with("firefox").then_some("-private-window"))
}

/// The program in a shell `open` command: the quoted path, or everything
/// up to the first space.
#[cfg_attr(not(windows), allow(dead_code))]
fn command_program(command: &str) -> Option<String> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command.split(' ').next()?,
    };
    (!program.is_empty()).then(|| program.to_owned())
}

/// `getDefaultBrowserExecutable`: what opens http links. C++ asks every
/// time; menus ask every frame, so the answer is kept for a few seconds.
fn default_browser() -> Option<String> {
    const FRESH: std::time::Duration = std::time::Duration::from_secs(5);
    static BROWSER: Mutex<Option<(std::time::Instant, Option<String>)>> = Mutex::new(None);
    let mut cached = BROWSER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match &*cached {
        Some((at, browser)) if at.elapsed() < FRESH => browser.clone(),
        _ => {
            let browser = find_default_browser();
            *cached = Some((std::time::Instant::now(), browser.clone()));
            browser
        }
    }
}

/// `getAssociatedExecutable` for the `http` protocol: the user's choice,
/// then the `.html` and `.htm` file types.
#[cfg(windows)]
fn find_default_browser() -> Option<String> {
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};

    let prog_id = |key: &str| {
        CURRENT_USER
            .open(key)
            .and_then(|k| k.get_string("ProgId"))
            .ok()
            .or_else(|| CLASSES_ROOT.open(key).and_then(|k| k.get_string("")).ok())
    };
    [
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice",
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.html\UserChoice",
        r".html",
        r".htm",
    ]
    .iter()
    .filter_map(|key| prog_id(key))
    .find_map(|id| {
        let command = CLASSES_ROOT
            .open(format!(r"{id}\shell\open\command"))
            .and_then(|k| k.get_string(""))
            .ok()?;
        command_program(&command)
    })
}

/// The app is Windows-only; elsewhere links open normally.
#[cfg(not(windows))]
fn find_default_browser() -> Option<String> {
    None
}

/// `supportsIncognitoLinks`: the default browser has a private mode we
/// know how to ask for.
pub fn supported() -> bool {
    default_browser().is_some_and(|b| private_switch(&b).is_some())
}

/// `openLinkIncognito`. Returns whether the browser started.
pub fn open_private(url: &str) -> bool {
    let Some((browser, switch)) = default_browser().and_then(|b| {
        let switch = private_switch(&b)?;
        Some((b, switch))
    }) else {
        return false;
    };
    std::process::Command::new(browser)
        .args([switch, url])
        .spawn()
        .is_ok()
}

/// `QDesktopServices::openUrl`, or the private window when `private` is
/// on and the browser supports it. Returns whether it opened.
pub fn open(url: &str, private: bool) -> bool {
    if private && supported() && open_private(url) {
        return true;
    }
    match webbrowser::open(url) {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!("could not open {url}: {err}");
            false
        }
    }
}

/// A link in chat (`Link::Url`): private with `openLinksIncognito`.
pub fn open_link(url: &str) -> bool {
    open(url, LINKS.load(Ordering::Relaxed))
}

/// `openStreamUrl`: a stream or player page, private with both
/// `openLinksIncognito` and `openStreamsIncognito`.
pub fn open_stream(url: &str) -> bool {
    open(
        url,
        LINKS.load(Ordering::Relaxed) && STREAMS.load(Ordering::Relaxed),
    )
}

/// "Search with ...": private with `searchIncognito`.
pub fn open_search(url: &str) -> bool {
    open(url, SEARCH.load(Ordering::Relaxed))
}

/// Whether searches open privately, for the menu's "in private mode".
pub fn search_is_private() -> bool {
    SEARCH.load(Ordering::Relaxed) && supported()
}

/// Whether links open privately by default (`/openurl`).
pub fn links_are_private() -> bool {
    LINKS.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_private_switches() {
        assert_eq!(
            private_switch(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            Some("-incognito")
        );
        assert_eq!(private_switch("msedge.exe"), Some("-inprivate"));
        assert_eq!(
            private_switch("/usr/bin/firefox-esr"),
            Some("-private-window")
        );
        assert_eq!(private_switch("FIREFOX.EXE"), Some("-private-window"));
        assert_eq!(private_switch("iexplore.exe"), None);
    }

    #[test]
    fn reads_the_program_of_an_open_command() {
        assert_eq!(
            command_program(r#""C:\Program Files\Mozilla Firefox\firefox.exe" -osint -url "%1""#)
                .as_deref(),
            Some(r"C:\Program Files\Mozilla Firefox\firefox.exe")
        );
        assert_eq!(
            command_program("chrome.exe %1").as_deref(),
            Some("chrome.exe")
        );
        assert_eq!(command_program("  "), None);
    }
}
