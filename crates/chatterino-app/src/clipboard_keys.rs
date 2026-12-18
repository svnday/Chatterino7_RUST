//! Cut/Copy/Paste shortcuts, translated by us instead of egui-winit.
//!
//! egui-winit swallows Ctrl+V when the clipboard holds neither text nor an
//! image (a file list copied in Explorer), so the image uploader would never
//! see it. With `NativeOptions::clipboard_shortcuts` off, this plugin does
//! what egui-winit did, for every window, and leaves such a paste as a plain
//! key press that [`is_paste_key`] recognizes.

use eframe::egui::{self, Event, Key, Modifiers};

/// `egui_winit::is_cut_command`.
fn is_cut_key(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Cut
        || (modifiers.command_only() && key == Key::X)
        || (cfg!(target_os = "windows") && modifiers.shift && key == Key::Delete)
}

/// `egui_winit::is_copy_command`.
fn is_copy_key(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Copy
        || (modifiers.command_only() && key == Key::C)
        || (cfg!(target_os = "windows") && modifiers.ctrl && key == Key::Insert)
}

/// `egui_winit::is_paste_command`.
pub fn is_paste_key(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Paste
        || (modifiers.command_only() && key == Key::V)
        || (cfg!(target_os = "windows") && modifiers.shift && key == Key::Insert)
}

/// What a paste shortcut turns into.
fn paste_event() -> Option<Event> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    if let Ok(text) = clipboard.get_text() {
        let text = text.replace("\r\n", "\n");
        return (!text.is_empty()).then_some(Event::Paste(text));
    }
    let image = clipboard.get_image().ok()?;
    Some(Event::PasteImage(std::sync::Arc::new(
        egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.bytes),
    )))
}

pub struct ClipboardKeys;

impl egui::Plugin for ClipboardKeys {
    fn debug_name(&self) -> &'static str {
        "clipboard_keys"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let events = std::mem::take(&mut input.events);
        for event in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                repeat,
                ..
            } = &event
            else {
                input.events.push(event);
                continue;
            };
            if is_cut_key(*modifiers, *key) {
                input.events.push(Event::Cut);
            } else if is_copy_key(*modifiers, *key) {
                input.events.push(Event::Copy);
            } else if is_paste_key(*modifiers, *key) {
                match paste_event() {
                    Some(paste) => input.events.push(paste),
                    // Maybe a file list: the uploader reads it itself.
                    None if !repeat => input.events.push(event),
                    None => {}
                }
            } else {
                input.events.push(event);
            }
        }
    }
}
