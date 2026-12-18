//! What Streamlink is run with and what its answers mean, from
//! `util/StreamLink.cpp`. Starting the process and the dialogs are the
//! app's; nothing here depends on the UI.

/// The "Preferred quality" setting (`StreamLinkPreferredQuality`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferredQuality {
    Choose,
    Source,
    High,
    Medium,
    Low,
    AudioOnly,
}

/// `STREAMLINK_BINARY_NAME`.
pub const BINARY_NAME: &str = if cfg!(windows) {
    "streamlink.exe"
} else {
    "streamlink"
};

/// The default `prefixURL` of `openStreamlinkForChannelOrUrl`.
pub const TWITCH_PREFIX: &str = "twitch.tv/";

/// `getStreamlinkPath`: the custom folder (trimmed) joined with the
/// binary's name, or just the name, found through `PATH`.
pub fn binary_path(use_custom_path: bool, custom_path: &str) -> String {
    if use_custom_path {
        format!("{}/{BINARY_NAME}", custom_path.trim())
    } else {
        BINARY_NAME.to_owned()
    }
}

/// `showStreamlinkNotFoundError`'s text.
pub fn not_found_message(use_custom_path: bool) -> &'static str {
    if use_custom_path {
        "Unable to find Streamlink executable\nMake sure your custom path is pointing to the DIRECTORY where the streamlink executable is located"
    } else {
        "Unable to find Streamlink executable.\nIf you have Streamlink installed, you might need to enable the custom path option"
    }
}

/// `INFO_TEMPLATE`, shown in the selected split.
pub fn opening_message(channel_or_url: &str) -> String {
    format!("Opening {channel_or_url} in Streamlink ...")
}

/// The URL Streamlink gets: a link as it is, a channel name after the
/// prefix (`twitch.tv/` unless said otherwise).
pub fn url_for(channel_or_url: &str, prefix: &str) -> String {
    if crate::links::parse(channel_or_url).is_some() {
        channel_or_url.to_owned()
    } else {
        format!("{prefix}{channel_or_url}")
    }
}

/// The arguments that list a stream's qualities (`getStreamQualities`).
pub fn quality_query_args(url: &str) -> Vec<String> {
    vec![url.to_owned(), "--default-stream=KKona".to_owned()]
}

/// The quality and extra arguments for a preferred quality, `None` for
/// "Choose" (the quality popup asks).
pub fn preferred_quality_args(preferred: PreferredQuality) -> Option<(&'static str, Vec<String>)> {
    use PreferredQuality as Q;
    let (quality, exclude) = match preferred {
        Q::Choose => return None,
        Q::High => ("high,best", Some(">720p30")),
        Q::Medium => ("medium,best", Some(">540p30")),
        Q::Low => ("low,best", Some(">360p30")),
        Q::AudioOnly => ("audio,audio_only", None),
        Q::Source => ("best", None),
    };
    let args = match exclude {
        Some(exclude) => vec!["--stream-sorting-excludes".to_owned(), exclude.to_owned()],
        None => Vec::new(),
    };
    Some((quality, args))
}

/// `openStreamlink`'s arguments: the extra ones, the URL and the
/// quality without empty ones, then the "Additional options" split like
/// a command line (where empty arguments may be meant).
pub fn launch_args(url: &str, quality: &str, extra: &[String], options: &str) -> Vec<String> {
    let mut args: Vec<String> = extra
        .iter()
        .map(String::as_str)
        .chain([url, quality])
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    args.extend(split_command(options));
    args
}

/// `QProcess::splitCommand`: words split at whitespace, `"` groups
/// words and `"""` is a literal quote.
pub fn split_command(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut tmp = String::new();
    let mut quotes = 0;
    let mut in_quote = false;
    for c in command.chars() {
        if c == '"' {
            quotes += 1;
            if quotes == 3 {
                quotes = 0;
                tmp.push(c);
            }
            continue;
        }
        if quotes != 0 {
            if quotes == 1 {
                in_quote = !in_quote;
            }
            quotes = 0;
        }
        if !in_quote && c.is_whitespace() {
            if !tmp.is_empty() {
                args.push(std::mem::take(&mut tmp));
            }
        } else {
            tmp.push(c);
        }
    }
    if !tmp.is_empty() {
        args.push(tmp);
    }
    args
}

/// The qualities in `streamlink <url>`'s output, best first, or `None`
/// when its last line doesn't list them (an error to show).
pub fn parse_qualities(output: &str) -> Option<Vec<String>> {
    const PREFIX: &str = "Available streams: ";
    let last = output.trim().lines().last().unwrap_or_default().trim();
    let list = last.strip_prefix(PREFIX)?;
    let split: Vec<&str> = list.split(", ").collect();
    let mut options = Vec::new();
    let mut i = split.len();
    while i > 0 {
        i -= 1;
        let option = split[i];
        if option == "best)" {
            // One quality can be the best and the worst at once:
            // "900p60 (worst, best)".
            if i == 0 {
                break;
            }
            i -= 1;
            options.push(strip_suffix_chars(split[i], 7));
        } else if let Some(o) = option.strip_suffix(" (worst)") {
            options.push(o.to_owned());
        } else if let Some(o) = option.strip_suffix(" (best)") {
            options.push(o.to_owned());
        } else {
            options.push(option.to_owned());
        }
    }
    Some(options)
}

/// `QString::left(length() - n)`.
fn strip_suffix_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().take(count.saturating_sub(n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(binary_path(false, "C:/x"), BINARY_NAME);
        assert_eq!(
            binary_path(true, "  C:/Program Files/Streamlink/bin "),
            format!("C:/Program Files/Streamlink/bin/{BINARY_NAME}")
        );
    }

    #[test]
    fn urls() {
        assert_eq!(url_for("forsen", TWITCH_PREFIX), "twitch.tv/forsen");
        assert_eq!(
            url_for("https://www.youtube.com/watch?v=x", TWITCH_PREFIX),
            "https://www.youtube.com/watch?v=x"
        );
        assert_eq!(
            url_for("twitch.tv/forsen", TWITCH_PREFIX),
            "twitch.tv/forsen"
        );
    }

    #[test]
    fn preferred_qualities() {
        use PreferredQuality as Q;
        assert_eq!(preferred_quality_args(Q::Choose), None);
        assert_eq!(
            preferred_quality_args(Q::High),
            Some((
                "high,best",
                vec!["--stream-sorting-excludes".into(), ">720p30".into()]
            ))
        );
        assert_eq!(
            preferred_quality_args(Q::AudioOnly),
            Some(("audio,audio_only", vec![]))
        );
        assert_eq!(preferred_quality_args(Q::Source), Some(("best", vec![])));
    }

    #[test]
    fn launch_arguments() {
        let extra = vec!["--stream-sorting-excludes".into(), ">540p30".into()];
        assert_eq!(
            launch_args(
                "twitch.tv/a",
                "medium,best",
                &extra,
                "--player mpv --title \"a b\""
            ),
            [
                "--stream-sorting-excludes",
                ">540p30",
                "twitch.tv/a",
                "medium,best",
                "--player",
                "mpv",
                "--title",
                "a b"
            ]
        );
        assert_eq!(launch_args("twitch.tv/a", "", &[], ""), ["twitch.tv/a"]);
    }

    #[test]
    fn splits_like_qprocess() {
        assert_eq!(split_command("  a  b "), ["a", "b"]);
        assert_eq!(split_command(r#"a "b c" d"#), ["a", "b c", "d"]);
        assert_eq!(split_command(r#"say """hi""""#), ["say", "\"hi\""]);
        assert_eq!(split_command(r#"x"y z"w"#), ["xy zw"]);
        assert!(split_command("").is_empty());
    }

    #[test]
    fn qualities() {
        let out = "[cli][info] Found matching plugin twitch for URL twitch.tv/forsen\n\
                   Available streams: audio_only, 160p (worst), 360p, 480p, 720p60, 1080p60 (best)\n";
        assert_eq!(
            parse_qualities(out).unwrap(),
            ["1080p60", "720p60", "480p", "360p", "160p", "audio_only"]
        );
        assert_eq!(
            parse_qualities("Available streams: 900p60 (worst, best)").unwrap(),
            ["900p60"]
        );
        assert_eq!(
            parse_qualities("error: No playable streams found on this URL"),
            None
        );
        assert_eq!(parse_qualities(""), None);
    }
}
