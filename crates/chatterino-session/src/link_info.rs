//! Link previews: `providers/links/LinkResolver.cpp` and `LinkInfo.cpp`.
//!
//! With "Enable link previews" on, every link shown asks the link resolver
//! API (`CHATTERINO2_LINK_RESOLVER_URL`) for a tooltip text, an optional
//! thumbnail and, with "Unshort links", the URL the link leads to. The
//! answers are kept per URL for the whole run, like a message's `LinkInfo`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};

use chatterino_settings::{
    Settings,
    enums::{EmoteTooltipScale, ThumbnailPreviewMode},
    keys,
};
use tokio::runtime::Handle;

use crate::Repaint;

/// How long a failed lookup is kept before asking again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

const DEFAULT_RESOLVER_URL: &str = "https://braize.pajlada.com/chatterino/link_resolver/%1";

/// `LinkInfo::State`, without `Created` (not asked yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Resolved,
    Errored,
}

/// What is known about one link.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkInfo {
    pub state: State,
    pub tooltip: String,
    pub thumbnail: Option<String>,
    /// The URL after unshortening, when that is on.
    pub resolved_url: Option<String>,
}

impl LinkInfo {
    fn loading() -> Self {
        Self {
            state: State::Loading,
            tooltip: "Loading...".to_owned(),
            thumbnail: None,
            resolved_url: None,
        }
    }

    fn errored(error: &str) -> Self {
        Self {
            state: State::Errored,
            tooltip: format!("No link info found ({error})"),
            thumbnail: None,
            resolved_url: None,
        }
    }
}

/// The settings link and emote tooltips depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipOptions {
    /// `emoteTooltipScale`, as the factor applied to images.
    pub scale: f32,
    /// `emotesTooltipPreview`.
    pub preview: ThumbnailPreviewMode,
    /// `linkInfoTooltip`.
    pub link_info: bool,
    /// `thumbnailSize`: the side of the thumbnail box, 0 for none.
    pub thumbnail_size: i32,
    /// `unshortLinks`.
    pub unshort: bool,
    /// Streamer mode is on and `streamerModeHideLinkThumbnails` is set.
    pub hide_thumbnails: bool,
    /// `linksDoubleClickOnly`: links and other elements open on double
    /// click only.
    pub double_click_only: bool,
}

impl Default for TooltipOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            preview: ThumbnailPreviewMode::AlwaysShow,
            link_info: false,
            thumbnail_size: 0,
            unshort: false,
            hide_thumbnails: false,
            double_click_only: false,
        }
    }
}

impl TooltipOptions {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            scale: tooltip_scale(settings.get(&keys::EMOTE_TOOLTIP_SCALE)),
            preview: settings.get(&keys::EMOTES_TOOLTIP_PREVIEW),
            link_info: settings.get(&keys::LINK_INFO_TOOLTIP),
            thumbnail_size: settings.get(&keys::THUMBNAIL_SIZE),
            unshort: settings.get(&keys::UNSHORT_LINKS),
            // `isEnabled() && streamerModeHideLinkThumbnails`.
            hide_thumbnails: crate::streamer_mode::hides(
                settings,
                &keys::STREAMER_MODE_HIDE_LINK_THUMBNAILS,
            ),
            double_click_only: settings.get(&keys::LINKS_DOUBLE_CLICK_ONLY),
        }
    }

    /// Whether emote and badge tooltips show their image now
    /// (`ChannelView::mouseMoveEvent`'s `showThumbnail`).
    pub fn show_thumbnail(&self, only_shift: bool) -> bool {
        match self.preview {
            ThumbnailPreviewMode::AlwaysShow => true,
            ThumbnailPreviewMode::ShowOnShift => only_shift,
            ThumbnailPreviewMode::DontShow => false,
        }
    }
}

/// `getTooltipScale`.
pub fn tooltip_scale(scale: EmoteTooltipScale) -> f32 {
    match scale {
        EmoteTooltipScale::Small => 0.5,
        EmoteTooltipScale::Medium => 1.0,
        EmoteTooltipScale::Large => 1.5,
        EmoteTooltipScale::Huge => 2.0,
    }
}

static OPTIONS: RwLock<TooltipOptions> = RwLock::new(TooltipOptions {
    scale: 1.0,
    preview: ThumbnailPreviewMode::AlwaysShow,
    link_info: false,
    thumbnail_size: 0,
    unshort: false,
    hide_thumbnails: false,
    double_click_only: false,
});

/// Called every frame with the current settings.
pub fn set_options(options: TooltipOptions) {
    if let Ok(mut o) = OPTIONS.write() {
        *o = options;
    }
}

pub fn options() -> TooltipOptions {
    OPTIONS.read().map(|o| *o).unwrap_or_default()
}

struct Resolver {
    runtime: Handle,
    client: reqwest::Client,
    repaint: Repaint,
    links: Mutex<HashMap<String, (LinkInfo, Instant)>>,
}

static RESOLVER: OnceLock<Arc<Resolver>> = OnceLock::new();

/// Starts the resolver; without it links show no previews.
pub fn init(runtime: Handle, client: reqwest::Client, repaint: Repaint) {
    let _ = RESOLVER.set(Arc::new(Resolver {
        runtime,
        client,
        repaint,
        links: Mutex::new(HashMap::new()),
    }));
}

/// `LinkResolver::resolve`'s request URL.
fn request_url(base: &str, url: &str) -> String {
    let mut out = String::from(base);
    if !out.contains("%1") && !out.ends_with('/') {
        out.push('/');
    }
    let encoded = percent_encode(url);
    if out.contains("%1") {
        out.replace("%1", &encoded)
    } else {
        out + &encoded
    }
}

/// `QUrl::toPercentEncoding(url, {}, "/:")`: everything but unreserved
/// characters (`/` and `:` are encoded too).
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Qt rich text as plain lines: the resolver's tooltips are HTML
/// (`<b>`, `<br>`, entities), which Qt's tooltip label renders.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let Some(gt) = rest[lt..].find('>') else {
            out.push_str(&rest[lt..]);
            rest = "";
            break;
        };
        let tag = rest[lt + 1..lt + gt].trim().to_ascii_lowercase();
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_owned();
        if name == "br" || (closing && matches!(name.as_str(), "div" | "p" | "li" | "tr")) {
            out.push('\n');
        }
        rest = &rest[lt + gt + 1..];
    }
    out.push_str(rest);
    let text = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The resolver's JSON answer (`LinkResolver::resolve`'s `onSuccess`).
pub fn parse_response(body: &str) -> LinkInfo {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(body) else {
        return LinkInfo::errored("invalid response");
    };
    let text = |key: &str| root.get(key).and_then(|v| v.as_str());
    let ok = root.get("status").and_then(|v| v.as_i64()) == Some(200);
    let (response, thumbnail, resolved_url) = if ok {
        (
            text("tooltip").unwrap_or_default(),
            text("thumbnail")
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            text("link").filter(|l| !l.is_empty()).map(str::to_owned),
        )
    } else {
        (text("message").unwrap_or_default(), None, None)
    };
    LinkInfo {
        state: State::Resolved,
        tooltip: html_to_text(&percent_decode(response)),
        thumbnail,
        resolved_url,
    }
}

/// What is known about `url`, asking the resolver the first time. `None`
/// when previews are off or nothing is running.
pub fn lookup(url: &str) -> Option<LinkInfo> {
    let options = options();
    if !options.link_info {
        return None;
    }
    let resolver = RESOLVER.get()?;
    let mut links = resolver.links.lock().ok()?;
    if let Some((info, at)) = links.get(url) {
        // Failures are tried again after a while, as a new message would.
        if info.state != State::Errored || at.elapsed() < RETRY_AFTER {
            return Some(info.clone());
        }
    }
    let info = LinkInfo::loading();
    links.insert(url.to_owned(), (info.clone(), Instant::now()));
    drop(links);

    let base = std::env::var("CHATTERINO2_LINK_RESOLVER_URL")
        .unwrap_or_else(|_| DEFAULT_RESOLVER_URL.to_owned());
    let request = chatterino_providers::resolve_url(&request_url(&base, url));
    let resolver = resolver.clone();
    let url = url.to_owned();
    resolver.runtime.clone().spawn(async move {
        let result = async {
            let response = resolver
                .client
                .get(request)
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let status = response.status();
            let body = response.text().await.map_err(|e| e.to_string())?;
            // NetworkRequest's onError: any non-2xx answer.
            if status.is_success() {
                Ok(parse_response(&body))
            } else {
                Err(format!("HTTP {}", status.as_u16()))
            }
        }
        .await
        .unwrap_or_else(|e| LinkInfo::errored(&e));
        if let Ok(mut links) = resolver.links.lock() {
            links.insert(url, (result, Instant::now()));
        }
        resolver.repaint.request_repaint();
    });
    Some(info)
}

/// Asks the resolver about `url` if it never was, for a link that came
/// into view. Unlike [`lookup`] it doesn't try failed ones again.
pub fn prefetch(url: &str) {
    if !options().link_info {
        return;
    }
    let known = RESOLVER
        .get()
        .and_then(|resolver| Some(resolver.links.lock().ok()?.contains_key(url)));
    if known == Some(false) {
        let _ = lookup(url);
    }
}

/// The URL clicking a link opens: the unshortened one when that is on and
/// known.
pub fn open_url(url: &str) -> String {
    if options().unshort
        && let Some(resolver) = RESOLVER.get()
        && let Ok(links) = resolver.links.lock()
        && let Some(resolved) = links.get(url).and_then(|(i, _)| i.resolved_url.clone())
    {
        return resolved;
    }
    url.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_url_encodes_like_qt() {
        assert_eq!(
            request_url("https://x/api/%1", "https://a.b/c?d=e f"),
            "https://x/api/https%3A%2F%2Fa.b%2Fc%3Fd%3De%20f"
        );
        assert_eq!(
            request_url("https://x/api", "http://a.b"),
            "https://x/api/http%3A%2F%2Fa.b"
        );
    }

    #[test]
    fn success_has_tooltip_thumbnail_and_unshorted_link() {
        let body = r#"{"status":200,"tooltip":"Title%0AAuthor","thumbnail":"https://i/t.png","link":"https://long"}"#;
        let info = parse_response(body);
        assert_eq!(info.state, State::Resolved);
        assert_eq!(info.tooltip, "Title\nAuthor");
        assert_eq!(info.thumbnail.as_deref(), Some("https://i/t.png"));
        assert_eq!(info.resolved_url.as_deref(), Some("https://long"));
    }

    #[test]
    fn failure_shows_the_api_message() {
        let info = parse_response(r#"{"status":404,"message":"No link info found"}"#);
        assert_eq!(info.tooltip, "No link info found");
        assert_eq!(info.thumbnail, None);
        assert_eq!(parse_response("nope").state, State::Errored);
    }

    #[test]
    fn percent_decode_keeps_bad_escapes_and_unicode() {
        assert_eq!(percent_decode("50%aé%41%+f%"), "50%aéA%+f%");
    }

    #[test]
    fn html_tooltips_become_lines() {
        let html = r#"<div style="text-align: left;"><b>Title &amp; more</b><br><b>Channel:</b> x<br/>Views: 1</div>"#;
        assert_eq!(html_to_text(html), "Title & more\nChannel: x\nViews: 1");
    }

    #[test]
    fn thumbnail_preview_modes() {
        let o = |preview| TooltipOptions {
            preview,
            ..Default::default()
        };
        assert!(o(ThumbnailPreviewMode::AlwaysShow).show_thumbnail(false));
        assert!(!o(ThumbnailPreviewMode::DontShow).show_thumbnail(true));
        assert!(o(ThumbnailPreviewMode::ShowOnShift).show_thumbnail(true));
        assert!(!o(ThumbnailPreviewMode::ShowOnShift).show_thumbnail(false));
    }

    #[test]
    fn scales() {
        assert_eq!(tooltip_scale(EmoteTooltipScale::Small), 0.5);
        assert_eq!(tooltip_scale(EmoteTooltipScale::Huge), 2.0);
    }
}
