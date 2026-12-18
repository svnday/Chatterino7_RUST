//! Uploading pasted or dropped images to the user's image host.
//!
//! Ported from `singletons/ImageUploader.cpp`, `SplitInput::handleImagePaste`,
//! `ResizingTextEdit::insertFromMimeData` and `Split::dropEvent`, using the
//! `/external/imageUploader/*` settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::Value;
use tokio::runtime::Handle;

/// `UPLOAD_DELAY`: the wait between uploads, so the host isn't spammed.
const UPLOAD_DELAY: Duration = Duration::from_secs(2);

/// `SUPPORTED_FORMATS`: uploaded as they are; other images become PNG.
const SUPPORTED_FORMATS: [(&str, &str); 5] = [
    ("apng", "image/apng"),
    ("png", "image/png"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// One file ready to upload (`RawImageData`).
#[derive(Debug, Clone, PartialEq)]
pub struct UploadFile {
    pub data: Vec<u8>,
    /// The file extension sent, e.g. `png`.
    pub format: String,
    /// The part's `Content-Type`, e.g. `image/png`.
    pub mime: String,
    /// Where it came from, for the upload log; `None` from the clipboard.
    pub path: Option<PathBuf>,
}

/// The uploader settings, read when an upload starts.
#[derive(Debug, Clone, Default)]
pub struct UploaderSettings {
    pub url: String,
    pub form_field: String,
    pub headers: String,
    /// `imageUploaderLink`: a pattern like `{data.link}`; empty means the
    /// response body is the link.
    pub link: String,
    pub deletion_link: String,
    /// Where `ImageUploader.json` goes.
    pub log_dir: Option<PathBuf>,
}

/// What an upload run reports back to the app.
#[derive(Debug, Clone, PartialEq)]
pub enum UploadEvent {
    /// A system message for the channel.
    System { channel: String, text: String },
    /// An upload finished: `link ` goes into the split's input.
    Uploaded {
        split: u64,
        channel: String,
        link: String,
        text: String,
    },
}

/// The uploader: one run at a time (`uploadMutex_`).
pub struct ImageUploader {
    runtime: Handle,
    http: reqwest::Client,
    ctx: eframe::egui::Context,
    busy: Arc<AtomicBool>,
    tx: Sender<UploadEvent>,
    rx: Receiver<UploadEvent>,
}

impl ImageUploader {
    pub fn new(runtime: Handle, http: reqwest::Client, ctx: eframe::egui::Context) -> Self {
        let (tx, rx) = channel();
        Self {
            runtime,
            http,
            ctx,
            busy: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
        }
    }

    /// Events from running uploads.
    pub fn poll(&self) -> Vec<UploadEvent> {
        self.rx.try_iter().collect()
    }

    /// `ImageUploader::upload`: uploads `files` one by one, `split` gets
    /// the links typed into its input.
    pub fn upload(
        &self,
        files: Vec<UploadFile>,
        split: u64,
        channel: String,
        settings: UploaderSettings,
    ) {
        let send = {
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            move |event| {
                let _ = tx.send(event);
                ctx.request_repaint();
            }
        };
        if files.is_empty() {
            return;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            send(UploadEvent::System {
                channel,
                text: "Please wait until the upload finishes.".to_owned(),
            });
            return;
        }
        send(UploadEvent::System {
            channel: channel.clone(),
            text: "Started upload...".to_owned(),
        });
        let (http, busy) = (self.http.clone(), self.busy.clone());
        self.runtime.spawn(async move {
            // Cleared however the task ends.
            let _busy = BusyGuard(busy);
            let total = files.len();
            for (i, file) in files.into_iter().enumerate() {
                if i > 0 {
                    tokio::time::sleep(UPLOAD_DELAY).await;
                }
                let path = file.path.clone();
                match upload_one(&http, &settings, file).await {
                    Ok((link, deletion)) => {
                        let left = total - i - 1;
                        send(UploadEvent::Uploaded {
                            split,
                            channel: channel.clone(),
                            text: result_text(&link, &deletion, left),
                            link: link.clone(),
                        });
                        if let Some(dir) = &settings.log_dir
                            && let Err(err) =
                                log_to_file(dir, path.as_deref(), &link, &deletion, &channel)
                        {
                            send(UploadEvent::System {
                                channel: channel.clone(),
                                text: err,
                            });
                        }
                    }
                    Err(text) => {
                        // Later uploads are dropped after a failure.
                        send(UploadEvent::System {
                            channel: channel.clone(),
                            text,
                        });
                        break;
                    }
                }
            }
        });
    }
}

/// Clears the uploader's busy flag when dropped.
struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// How long one upload may take before it counts as failed.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// `sendImageUploadRequest`, then the link and deletion link from the
/// response (`handleSuccessfulUpload`) or the error (`handleFailedUpload`).
async fn upload_one(
    http: &reqwest::Client,
    settings: &UploaderSettings,
    file: UploadFile,
) -> Result<(String, String), String> {
    let part = reqwest::multipart::Part::bytes(file.data)
        .file_name(format!("control_v.{}", file.format))
        .mime_str(&file.mime)
        .map_err(|e| format!("An error happened while uploading your image: {e}"))?;
    let form = reqwest::multipart::Form::new().part(settings.form_field.clone(), part);
    let mut request = http
        .post(&settings.url)
        .timeout(UPLOAD_TIMEOUT)
        .multipart(form);
    for (name, value) in parse_header_list(&settings.headers) {
        request = request.header(name, value);
    }
    let response = request
        .send()
        .await
        .map_err(|e| format!("An error happened while uploading your image: {e}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("An error happened while uploading your image: {e}"))?;
    if !status.is_success() {
        return Err(failure_text(&status.to_string(), &body));
    }
    let link = if settings.link.is_empty() {
        body.clone()
    } else {
        link_from_response(&body, &settings.link)
    };
    let deletion = if settings.deletion_link.is_empty() {
        String::new()
    } else {
        link_from_response(&body, &settings.deletion_link)
    };
    Ok((link, deletion))
}

/// `handleFailedUpload`: the error, with the API's `code` and `error`.
fn failure_text(error: &str, body: &str) -> String {
    let mut text = format!("An error happened while uploading your image: {error}");
    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(body) {
        if let Some(code) = obj.get("code") {
            let code: String = match code {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }
            .chars()
            .take(20)
            .collect();
            text.push_str(&format!(" - code: {code}"));
        }
        if let Some(error) = obj.get("error").and_then(Value::as_str)
            && !error.is_empty()
        {
            let error: String = error.chars().take(300).collect();
            text.push_str(&format!(" - error: {}", error.trim()));
        }
    }
    text
}

/// `MessageBuilder(imageUploaderResultMessage, ...)`.
fn result_text(link: &str, deletion: &str, left: usize) -> String {
    let mut text = format!("Your image has been uploaded to {link}");
    if !deletion.is_empty() {
        text.push_str(&format!(" (Deletion link: {deletion})"));
    }
    text.push('.');
    if left > 0 {
        // 2 seconds between uploads and about 1 second of uploading.
        let seconds = left as u64 * (UPLOAD_DELAY.as_secs() + 1);
        text.push_str(&format!(
            " {left} left. Please wait until all of them are uploaded. About {seconds} seconds left."
        ));
    }
    text
}

/// `parseHeaderList`: `Name: value; Other: value`.
pub fn parse_header_list(text: &str) -> Vec<(String, String)> {
    text.split(';')
        .filter_map(|pair| {
            let (name, value) = pair.split_once(':')?;
            let (name, value) = (name.trim(), value.trim());
            (!name.is_empty() && !value.is_empty()).then(|| (name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// `getJSONValue`: follows a dotted path (`data.files.0.url`) into JSON.
pub fn json_value(root: &Value, pattern: &str) -> String {
    let mut value = root;
    for key in pattern.split('.') {
        let next = match value {
            Value::Object(map) => map.get(key),
            Value::Array(items) => match key.parse::<usize>() {
                Ok(i) => items.get(i),
                Err(_) => Some(value),
            },
            // A scalar: no need to go on.
            _ => break,
        };
        match next {
            Some(next) => value = next,
            None => return String::new(),
        }
    }
    match value {
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// `getLinkFromResponse`: fills each `{path}` in `pattern` from the JSON
/// response.
pub fn link_from_response(body: &str, pattern: &str) -> String {
    let root: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        // `{(.+)}` with inverted greediness: the shortest non-empty match.
        let Some(first) = rest[open + 1..].chars().next() else {
            break;
        };
        let from = open + 1 + first.len_utf8();
        let Some(close) = rest.get(from..).and_then(|r| r.find('}')).map(|c| c + from) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&json_value(&root, &rest[open + 1..close]));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// `logToFile`: adds the upload to `ImageUploader.json` in the logs folder.
fn log_to_file(
    dir: &Path,
    path: Option<&Path>,
    link: &str,
    deletion: &str,
    channel: &str,
) -> Result<(), String> {
    let file = dir.join("ImageUploader.json");
    let failed = || format!("Failed to open log file with links at {}", file.display());
    std::fs::create_dir_all(dir).map_err(|_| failed())?;
    let mut entries = match std::fs::read_to_string(&file) {
        Ok(text) if !text.trim().is_empty() => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Array(entries)) => entries,
            _ => Vec::new(),
        },
        Ok(_) => Vec::new(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(failed()),
    };
    entries.push(serde_json::json!({
        "channelName": channel,
        "deletionLink": (!deletion.is_empty()).then_some(deletion),
        "imageLink": link,
        "localPath": path.map(|p| p.display().to_string()),
        "timestamp": chrono::Utc::now().timestamp(),
    }));
    let text = serde_json::to_string_pretty(&Value::Array(entries)).map_err(|_| failed())?;
    // Write then rename, like QSaveFile.
    let temp = dir.join("ImageUploader.json.tmp");
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, &file))
        .map_err(|_| failed())
}

/// The upload format of a file, by its extension (`uploadFormat`).
fn supported_format(path: &Path) -> Option<(&'static str, &'static str)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let ext = if ext == "jpg" { "jpeg".to_owned() } else { ext };
    SUPPORTED_FORMATS.iter().copied().find(|(f, _)| *f == ext)
}

/// Whether a path looks like an image (`mime.name().startsWith("image")`).
fn is_image_path(path: &Path) -> bool {
    supported_format(path).is_some() || image::ImageFormat::from_path(path).is_ok()
}

/// Whether any of the paths is an image (`insertFromMimeData`).
pub fn has_uploadable(paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| is_image_path(p))
}

/// `getImagesFromUrls` and `processImages`: copied or dropped files;
/// supported image formats as they are, other images as PNG, and (from
/// Technorino) any other file as it is, with its own content type.
pub fn files_from_paths(paths: &[PathBuf]) -> Result<Vec<UploadFile>, String> {
    let mut files = Vec::new();
    for path in paths {
        if let Some((format, mime)) = supported_format(path) {
            let data = std::fs::read(path).map_err(|_| "Failed to open file :(".to_owned())?;
            files.push(UploadFile {
                data,
                format: format.to_owned(),
                mime: mime.to_owned(),
                path: Some(path.clone()),
            });
        } else if is_image_path(path) {
            let Ok(image) = image::open(path) else {
                // A format we can't decode (bmp, tiff, ...) goes up as it
                // is, like any other file.
                let data = std::fs::read(path).map_err(|_| "Couldn't load image :(".to_owned())?;
                files.push(other_file(data, path));
                continue;
            };
            let data = png(&image).ok_or_else(|| {
                format!(
                    "Cannot upload file: {}. Couldn't convert image to png.",
                    path.display()
                )
            })?;
            files.push(png_file(data, Some(path.clone())));
        } else {
            let data = std::fs::read(path).map_err(|_| "Failed to open file :(".to_owned())?;
            files.push(other_file(data, path));
        }
    }
    if files.is_empty() {
        return Err("no valid images to upload".to_owned());
    }
    Ok(files)
}

/// A file that isn't an image: Technorino sends it with `mime.name()` and
/// `mime.preferredSuffix()`; here the content type comes from the
/// extension and the format is the extension itself.
fn other_file(data: Vec<u8>, path: &Path) -> UploadFile {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map_or_else(|| "bin".to_owned(), str::to_ascii_lowercase);
    UploadFile {
        data,
        format,
        mime: mime.essence_str().to_owned(),
        path: Some(path.to_path_buf()),
    }
}

fn png(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn png_file(data: Vec<u8>, path: Option<PathBuf>) -> UploadFile {
    UploadFile {
        data,
        format: "png".to_owned(),
        mime: "image/png".to_owned(),
        path,
    }
}

/// What the clipboard holds that the uploader takes.
pub enum Clipboard {
    /// Nothing to upload: paste the text as usual.
    Text,
    Files(Result<Vec<UploadFile>, String>),
}

/// `insertFromMimeData` with the uploader on: copied image files, then a
/// copied image, otherwise a normal paste.
pub fn read_clipboard() -> Clipboard {
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return Clipboard::Text;
    };
    if let Ok(paths) = clipboard.get().file_list()
        && has_uploadable(&paths)
    {
        return Clipboard::Files(files_from_paths(&paths));
    }
    match clipboard.get_image() {
        Ok(image) => {
            let Some(buffer) = image::RgbaImage::from_raw(
                image.width as u32,
                image.height as u32,
                image.bytes.into_owned(),
            ) else {
                return Clipboard::Files(Err(
                    "Clipboard reported an image, but it couldn't be loaded.".to_owned(),
                ));
            };
            Clipboard::Files(
                png(&image::DynamicImage::ImageRgba8(buffer))
                    .map(|data| vec![png_file(data, None)])
                    .ok_or_else(|| "Cannot upload file, failed to convert to png.".to_owned()),
            )
        }
        Err(_) => Clipboard::Text,
    }
}

/// Whether a paste shortcut was pressed this frame (`Paste`/`PasteImage`
/// from [`crate::clipboard_keys`], or the bare key when the clipboard holds
/// files).
pub fn paste_pressed(ctx: &eframe::egui::Context) -> bool {
    use eframe::egui::Event;
    ctx.input(|i| {
        i.events.iter().any(|e| match e {
            Event::Paste(_) | Event::PasteImage(_) => true,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => crate::clipboard_keys::is_paste_key(*modifiers, *key),
            _ => false,
        })
    })
}

/// Takes the paste out of this frame's events so the text box doesn't also
/// paste it.
pub fn take_paste(ctx: &eframe::egui::Context) {
    use eframe::egui::Event;
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            Event::Paste(_) | Event::PasteImage(_) => false,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => !crate::clipboard_keys::is_paste_key(*modifiers, *key),
            _ => true,
        });
    });
}

/// `Split::dropEvent`: files dropped on `rect` this frame, taken so no
/// other split gets them. `None` when nothing uploadable was dropped there.
/// Without a known pointer position (the drag came from outside the
/// window), the drop goes to the split for which `fallback` is set.
pub fn take_dropped(
    ctx: &eframe::egui::Context,
    rect: eframe::egui::Rect,
    fallback: bool,
) -> Option<Result<Vec<UploadFile>, String>> {
    ctx.input_mut(|i| {
        let over = match i.pointer.latest_pos() {
            Some(pos) => rect.contains(pos),
            None => fallback,
        };
        let paths: Vec<PathBuf> = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        // `Split::dropEvent` takes any dropped files (`hasUrls`).
        if !over || paths.is_empty() {
            return None;
        }
        i.raw.dropped_files.clear();
        Some(files_from_paths(&paths))
    })
}

/// The text of `SplitInput::handleImagePaste`'s confirmation.
pub const CONFIRM_TEXT: &str = "You are uploading an image to a 3rd party service not in \
     control of the Chatterino team. You may not be able to remove the image from the site. \
     Are you okay with this?";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_lists_split_on_semicolons() {
        assert_eq!(
            parse_header_list("Authorization: secret key; X-Empty: ;bad;Next:boo:x"),
            [
                ("Authorization".to_owned(), "secret key".to_owned()),
                ("Next".to_owned(), "boo:x".to_owned()),
            ]
        );
    }

    #[test]
    fn links_come_from_the_json_response() {
        let body = r#"{"foo": {"bar": [1, "baz", "qox"]}, "link": "https://i.example/a.png"}"#;
        assert_eq!(
            link_from_response(body, "https://example.com/{foo.bar.1}.{foo.bar.2}"),
            "https://example.com/baz.qox"
        );
        assert_eq!(
            link_from_response(body, "{link}"),
            "https://i.example/a.png"
        );
        assert_eq!(link_from_response(body, "{missing.key}"), "");
        assert_eq!(link_from_response("not json", "x{a}y"), "xy");
        assert_eq!(link_from_response(body, "no braces"), "no braces");
        // A multi-byte character right after `{`.
        assert_eq!(link_from_response(r#"{"é": "x"}"#, "a{é}b"), "axb");
        assert_eq!(link_from_response(body, "trailing {"), "trailing {");
    }

    #[test]
    fn failures_add_the_api_code_and_error() {
        assert_eq!(
            failure_text("400 Bad Request", r#"{"code": 42, "error": " too big "}"#),
            "An error happened while uploading your image: 400 Bad Request - code: 42 - error: too big"
        );
        assert_eq!(
            failure_text("500", "oops"),
            "An error happened while uploading your image: 500"
        );
    }

    #[test]
    fn results_say_how_many_are_left() {
        assert_eq!(
            result_text("https://a/b", "", 0),
            "Your image has been uploaded to https://a/b."
        );
        assert_eq!(
            result_text("https://a/b", "https://a/del", 2),
            "Your image has been uploaded to https://a/b (Deletion link: https://a/del). \
             2 left. Please wait until all of them are uploaded. About 6 seconds left."
        );
    }

    #[test]
    fn files_keep_supported_formats_convert_others_and_send_the_rest() {
        let dir = std::env::temp_dir().join(format!("chatterino-upload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("a.PNG");
        let bmp_path = dir.join("b.bmp");
        let txt_path = dir.join("c.txt");
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        image
            .save_with_format(&png_path, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&bmp_path, b"not really a bmp").unwrap();
        std::fs::write(&txt_path, b"text").unwrap();

        let files = files_from_paths(&[png_path.clone(), txt_path.clone()]).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].format, "png");
        assert_eq!(files[0].path.as_deref(), Some(png_path.as_path()));
        // Technorino: other files go up as they are.
        assert_eq!(files[1].format, "txt");
        assert_eq!(files[1].mime, "text/plain");
        assert_eq!(files[1].data, b"text");
        // A paste only uploads when an image is among the files.
        assert!(!has_uploadable(std::slice::from_ref(&txt_path)));
        // An image we can't decode is sent as it is.
        let files = files_from_paths(&[bmp_path]).unwrap();
        assert_eq!(
            (files[0].format.as_str(), files[0].mime.as_str()),
            ("bmp", "image/bmp")
        );
        let odd = dir.join("noext");
        std::fs::write(&odd, b"x").unwrap();
        let files = files_from_paths(&[odd]).unwrap();
        assert_eq!(
            (files[0].format.as_str(), files[0].mime.as_str()),
            ("bin", "application/octet-stream")
        );
        assert_eq!(
            files_from_paths(&[]).unwrap_err(),
            "no valid images to upload"
        );

        log_to_file(&dir, Some(&png_path), "https://l", "", "forsen").unwrap();
        log_to_file(&dir, None, "https://m", "https://d", "forsen").unwrap();
        let log: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("ImageUploader.json")).unwrap())
                .unwrap();
        assert_eq!(log.as_array().unwrap().len(), 2);
        assert_eq!(log[0]["deletionLink"], Value::Null);
        assert_eq!(log[1]["deletionLink"], "https://d");
        assert_eq!(log[1]["localPath"], Value::Null);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod link_tests {
    #[test]
    fn result_links_parse_without_their_punctuation() {
        let text = super::result_text("https://i.imgur.com/a.png", "https://i.imgur.com/del/x", 0);
        let msg = chatterino_core::Message::system(&text);
        let urls: Vec<String> = msg
            .words
            .iter()
            .filter_map(|w| w.link(&msg.text).map(|l| l.url.clone()))
            .collect();
        assert_eq!(
            urls,
            ["https://i.imgur.com/a.png", "https://i.imgur.com/del/x"]
        );
    }
}
