//! The External tools page.
//!
//! Ported from `widgets/settingspages/ExternalToolsPage.cpp` (a
//! `GeneralPageView` without navigation). The spell checker group is only
//! built with `CHATTERINO_WITH_SPELLCHECK`, which release builds don't set,
//! so it is left out.

use chatterino_settings::enums::StreamLinkPreferredQuality;
use chatterino_settings::keys;

use super::view::{Action, Item, Layout, Widget};

/// `STREAMLINK_BINARY_NAME` (`util/StreamLink.hpp`).
pub const STREAMLINK_BINARY_NAME: &str = if cfg!(windows) {
    "streamlink.exe"
} else {
    "streamlink"
};

/// `formatRichNamedLink` (the C++ also colors the link white).
fn link(url: &str, name: &str) -> String {
    format!("<a href=\"{url}\">{name}</a>")
}

pub fn layout() -> Vec<Item> {
    let mut l = Layout::default();

    l.title("Streamlink");
    l.description(
        "Streamlink is a command-line utility that pipes video streams from various services into a video player, such as VLC. Make sure to edit the configuration file before you use it!",
    );
    l.description(format!(
        "{} {} {}",
        link("https://streamlink.github.io/", "Website"),
        link(
            "https://github.com/streamlink/streamlink/releases/latest",
            "Download"
        ),
        link(
            "https://streamlink.github.io/cli.html#twitch",
            "Documentation"
        ),
    ));
    l.add(Widget::checkbox(
        "Use custom path (Enable if using non-standard streamlink installation path)",
        &keys::STREAMLINK_USE_CUSTOM_PATH,
    ));
    l.description(format!(
        "Chatterino expects the executable to be called \"{STREAMLINK_BINARY_NAME}\"."
    ));
    l.add(
        Widget::line_edit(
            "Custom streamlink path",
            &keys::STREAMLINK_PATH,
            "Path to folder where Streamlink executable can be found",
        )
        .enabled_if(|s| s.get(&keys::STREAMLINK_USE_CUSTOM_PATH)),
    );
    l.add(Widget::enum_dropdown(
        "Preferred quality",
        &keys::PREFERRED_QUALITY,
        StreamLinkPreferredQuality::ALL,
        StreamLinkPreferredQuality::name,
    ));
    l.add(Widget::line_edit(
        "Additional options",
        &keys::STREAMLINK_OPTS,
        "",
    ));

    l.title("Custom stream player");
    l.description(
        "You can open Twitch streams directly in any video player that has built-in Twitch support and its own URI Scheme.\nE.g.: IINA for macOS and PotPlayer (with extension) for Windows.\n\nWith this value set, you will get the option to \"Open in custom player\" when right-clicking a channel header.",
    );
    l.add(Widget::line_edit(
        "Custom stream player URI Scheme",
        &keys::CUSTOM_URI_SCHEME,
        "custom-player-scheme://",
    ));

    l.title("Image Uploader");
    l.description(format!(
        "You can set custom host for uploading images, like imgur.com or s-ul.eu.\nCheck {} for help.",
        link("https://chatterino.com/help/image-uploader", "this guide")
    ));
    l.add(Widget::checkbox(
        "Enable image uploader",
        &keys::IMAGE_UPLOADER_ENABLED,
    ));
    l.add(Widget::checkbox(
        "Ask for confirmation when uploading an image",
        &keys::ASK_ON_IMAGE_UPLOAD,
    ));
    l.add(Widget::line_edit(
        "Request URL",
        &keys::IMAGE_UPLOADER_URL,
        "",
    ));
    l.add(Widget::line_edit(
        "Form field",
        &keys::IMAGE_UPLOADER_FORM_FIELD,
        "",
    ));
    l.add(Widget::line_edit(
        "Extra Headers",
        &keys::IMAGE_UPLOADER_HEADERS,
        "",
    ));
    l.add(Widget::line_edit(
        "Image link",
        &keys::IMAGE_UPLOADER_LINK,
        "",
    ));
    l.add(Widget::line_edit(
        "Deletion link",
        &keys::IMAGE_UPLOADER_DELETION_LINK,
        "",
    ));
    l.description(
        "Export your current image uploader settings as JSON to share with others, or import settings from clipboard (compatible with ShareX .sxcu format).",
    );
    l.add(Widget::buttons(vec![
        (
            "Import Settings from Clipboard",
            Action::ImportImageUploader,
        ),
        ("Export Settings to Clipboard", Action::ExportImageUploader),
    ]));

    l.items
}

#[cfg(test)]
mod tests {
    use super::super::view;
    use super::*;

    #[test]
    fn search_finds_rows_and_descriptions() {
        let items = layout();
        assert!(view::filter(&items, "streamlink").any);
        assert!(view::filter(&items, "uri scheme").any);
        assert!(view::filter(&items, "export settings").any);
        assert!(!view::filter(&items, "zzzz").any);
    }
}
