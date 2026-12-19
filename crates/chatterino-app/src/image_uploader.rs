//! Pasted and dropped files in the egui input box. The uploader itself is
//! `chatterino_session::uploads`.

use std::path::PathBuf;

pub use chatterino_session::uploads::*;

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
