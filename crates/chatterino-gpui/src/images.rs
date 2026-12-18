//! Emote and badge images: downloaded through the shared disk cache on
//! the Tokio runtime, then handed to GPUI, which decodes and animates
//! them.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use chatterino_providers::cache::DiskCache;
use chatterino_session::Repaint;
use tokio::runtime::Handle;

/// An image GPUI can draw, and its size in pixels.
#[derive(Clone)]
pub struct Loaded {
    pub image: Arc<gpui::Image>,
    pub size: [f32; 2],
}

enum Entry {
    Loading,
    Ready(Loaded),
    Failed,
}

pub struct Images {
    runtime: Handle,
    client: reqwest::Client,
    cache: Arc<DiskCache>,
    repaint: Repaint,
    entries: HashMap<String, Entry>,
    done_tx: Sender<(String, Option<Loaded>)>,
    done_rx: Receiver<(String, Option<Loaded>)>,
}

impl Images {
    pub fn new(
        runtime: Handle,
        client: reqwest::Client,
        cache: DiskCache,
        repaint: Repaint,
    ) -> Self {
        let (done_tx, done_rx) = channel();
        Self {
            runtime,
            client,
            cache: Arc::new(cache),
            repaint,
            entries: HashMap::new(),
            done_tx,
            done_rx,
        }
    }

    /// The image at `url` once it has loaded; asking starts the download.
    pub fn get(&mut self, url: &str) -> Option<Loaded> {
        match self.entries.get(url) {
            Some(Entry::Ready(loaded)) => Some(loaded.clone()),
            Some(Entry::Loading | Entry::Failed) => None,
            None => {
                self.entries.insert(url.to_owned(), Entry::Loading);
                self.start(url.to_owned());
                None
            }
        }
    }

    /// Takes in finished downloads. `true` when any image changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((url, loaded)) = self.done_rx.try_recv() {
            self.entries
                .insert(url, loaded.map_or(Entry::Failed, Entry::Ready));
            changed = true;
        }
        changed
    }

    fn start(&self, url: String) {
        let client = self.client.clone();
        let cache = self.cache.clone();
        let done = self.done_tx.clone();
        let repaint = self.repaint.clone();
        self.runtime.spawn(async move {
            let loaded = match cache.get(&client, &url).await {
                Ok((bytes, _)) => {
                    let loaded = load(bytes);
                    if loaded.is_none() {
                        tracing::warn!(%url, "image is in a format the GPUI renderer can't show");
                    }
                    loaded
                }
                Err(err) => {
                    tracing::warn!(%url, %err, "image download failed");
                    None
                }
            };
            let _ = done.send((url, loaded));
            repaint.request_repaint();
        });
    }
}

/// Reads the format and size from the file's header; GPUI decodes the
/// rest when it first draws the image.
fn load(bytes: Vec<u8>) -> Option<Loaded> {
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let format = match reader.format()? {
        image::ImageFormat::Png => gpui::ImageFormat::Png,
        image::ImageFormat::Jpeg => gpui::ImageFormat::Jpeg,
        image::ImageFormat::WebP => gpui::ImageFormat::Webp,
        image::ImageFormat::Gif => gpui::ImageFormat::Gif,
        _ => return None,
    };
    let (width, height) = reader.into_dimensions().ok()?;
    Some(Loaded {
        image: Arc::new(gpui::Image::from_bytes(format, bytes)),
        size: [width as f32, height as f32],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_format_and_size_from_the_header() {
        let mut png = Vec::new();
        image::RgbaImage::new(28, 14)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let loaded = load(png).unwrap();
        assert_eq!(loaded.size, [28.0, 14.0]);
        assert_eq!(loaded.image.format(), gpui::ImageFormat::Png);
    }

    #[test]
    fn rejects_what_gpui_cannot_decode() {
        assert!(load(b"not an image".to_vec()).is_none());
    }
}
