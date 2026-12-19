//! The search popup: a window that searches a snapshot of one split's
//! messages (Ctrl+F, "Search…") or every split's (Ctrl+Shift+F).
//!
//! Ported from `widgets/helper/SearchPopup.cpp` and `Split::showSearch`.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use chatterino_core::{Channel, Message, search};
use eframe::egui;

use crate::chat_view::{ChatAction, ChatView};
use crate::emotes::Badges;
use crate::images::ImageStore;

/// View ids for popups, kept apart from splits and user cards.
const VIEW_ID_BASE: u64 = u64::MAX / 4;

/// One searched channel: the split it is shown in and its messages, with
/// the split's channel filters already applied.
pub struct Source<'a> {
    pub split: u64,
    pub channel: &'a str,
    pub messages: SourceMessages<'a>,
}

/// The messages of a [`Source`].
pub enum SourceMessages<'a> {
    /// Everything the channel has. A popup on one such source shares
    /// the channel's scrollback, including the part kept on disk, which
    /// is then only read as the popup searches it.
    Whole(&'a Channel),
    /// The messages that passed the split's filters.
    Some(Vec<Arc<Message>>),
}

struct Popup {
    id: u64,
    title: String,
    /// The split actions such as opening a user card go to.
    split: u64,
    snapshot: Channel,
    view: ChatView,
    query: String,
    predicates: Vec<search::Predicate>,
    focus: bool,
    open: bool,
    /// Its own window (`SearchPopup` is a top-level window in C++).
    window: crate::popup_viewport::DialogWindow,
}

#[derive(Default)]
pub struct SearchPopups {
    popups: Vec<Popup>,
    next_id: u64,
    /// `/appearance/messages/hideSimilar`.
    hide_similar: bool,
}

/// `SearchPopup::buildSnapshot`: the sources' messages, shared with their
/// channels.
fn build_snapshot(sources: &[Source<'_>]) -> Vec<Arc<Message>> {
    // A whole channel's messages on disk are read for this.
    let whole: Vec<Vec<Arc<Message>>> = sources
        .iter()
        .map(|s| {
            let mut all = Vec::new();
            if let SourceMessages::Whole(channel) = &s.messages {
                channel.for_each_message(&mut |m| all.push(Arc::clone(m)));
            }
            all
        })
        .collect();
    let sources: Vec<&[Arc<Message>]> = sources
        .iter()
        .zip(&whole)
        .map(|(s, whole)| match &s.messages {
            SourceMessages::Whole(_) => whole.as_slice(),
            SourceMessages::Some(messages) => messages.as_slice(),
        })
        .collect();
    search::snapshot(&sources)
}

impl SearchPopups {
    /// Whether none is open.
    pub fn is_empty(&self) -> bool {
        self.popups.is_empty()
    }

    /// `Split::showSearch`. `initial` is the selected text, if any.
    pub fn open(&mut self, sources: &[Source<'_>], initial: &str) {
        let Some(first) = sources.first() else {
            return;
        };
        self.next_id += 1;
        let names: Vec<String> = sources.iter().map(|s| s.channel.to_owned()).collect();
        let multi = sources.len() > 1;
        let mut snapshot = Channel::new(if multi { "multichannel" } else { first.channel });
        if let [
            Source {
                messages: SourceMessages::Whole(channel),
                ..
            },
        ] = sources
        {
            snapshot.share_messages_of(channel);
        } else {
            // Messages from several channels aren't in the order of their
            // seqs; the view keys them by position instead
            // (`view.search`). All of them are in memory here, shared
            // with their channels except the ones those keep on disk.
            snapshot.messages = build_snapshot(sources).into();
        }
        let mut view = ChatView::default();
        view.search = Some(multi);
        let query = initial.trim().to_owned();
        self.popups.push(Popup {
            id: self.next_id,
            title: search::window_title(&names),
            split: first.split,
            snapshot,
            view,
            predicates: search::parse_predicates(&query),
            query,
            focus: true,
            open: true,
            window: Default::default(),
        });
    }

    pub fn set_badge_options(&mut self, options: crate::chat_view::BadgeOptions) {
        for p in &mut self.popups {
            p.view.set_badge_options(options);
        }
    }

    pub fn set_timestamp_options(&mut self, options: &crate::chat_view::TimestampOptions) {
        for p in &mut self.popups {
            p.view.set_timestamp_options(options);
        }
    }

    pub fn set_header_options(&mut self, options: crate::chat_view::HeaderOptions) {
        for p in &mut self.popups {
            p.view.set_header_options(options);
        }
    }

    /// `MessageLayout`: `hideSimilar` hides similar messages in every view.
    pub fn set_hide_similar(&mut self, hide: bool) {
        self.hide_similar = hide;
    }

    pub fn set_hidden_messages(&mut self, hidden: crate::chat_view::HiddenMessages) {
        for p in &mut self.popups {
            p.view.set_hidden_messages(hidden);
        }
    }

    pub fn set_element_options(&mut self, options: crate::chat_view::ElementOptions) {
        for p in &mut self.popups {
            p.view.set_element_options(options);
        }
    }

    pub fn set_paint_options(&mut self, options: crate::chat_view::PaintOptions) {
        for p in &mut self.popups {
            p.view.paint = options;
        }
    }

    pub fn set_fade_history(&mut self, fade: bool) {
        for p in &mut self.popups {
            p.view.fade_history = fade;
        }
    }

    /// Draws every popup; returns the chat actions with the split they
    /// belong to.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        images: &mut ImageStore,
        badges: &Badges,
        badge_generation: u64,
    ) -> Vec<(u64, ChatAction)> {
        let mut actions = Vec::new();
        let hide_similar = self.hide_similar;
        for popup in &mut self.popups {
            let mut window = std::mem::take(&mut popup.window);
            let title = popup.title.clone();
            let shown = crate::popup_viewport::show(
                ctx,
                ("search-popup", popup.id),
                &title,
                egui::vec2(400.0, 600.0),
                egui::vec2(250.0, 200.0),
                &mut window,
                |ui| {
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut popup.query)
                            .hint_text("Type to search")
                            .desired_width(f32::INFINITY),
                    );
                    if popup.focus {
                        input.request_focus();
                        popup.focus = false;
                    }
                    if input.changed() {
                        popup.predicates = search::parse_predicates(&popup.query);
                    }
                    // The "delete" popup hotkey (Escape) closes it.
                    if input.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        popup.open = false;
                    }
                    ui.add_space(4.0);
                    let generation = {
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        popup.query.hash(&mut h);
                        hide_similar.hash(&mut h);
                        h.finish()
                    };
                    let predicates = &popup.predicates;
                    let include = |m: &Message| {
                        !(hide_similar && m.similar) && search::matches(predicates, m)
                    };
                    let size = ui.available_size().max(egui::vec2(300.0, 200.0));
                    ui.allocate_ui(size, |ui| {
                        let chat = popup.view.show(
                            ui,
                            VIEW_ID_BASE - popup.id,
                            &popup.snapshot,
                            images,
                            badges,
                            badge_generation,
                            Some((&include, generation)),
                        );
                        actions.extend(chat.into_iter().map(|a| (popup.split, a)));
                    });
                },
            );
            popup.window = window;
            popup.open &= !shown.close();
        }
        self.popups.retain(|p| p.open);
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(channel: &str, id: &str, secs: i64) -> Arc<Message> {
        let mut m = Message::system(id);
        m.id = Some(id.to_owned().into());
        m.channel = channel.to_owned().into();
        m.time = chrono::DateTime::from_timestamp(secs, 0).unwrap().into();
        Arc::new(m)
    }

    #[test]
    fn snapshots_dedupe_and_sort() {
        let (a1, a2, b1) = (msg("a", "1", 10), msg("a", "2", 30), msg("b", "3", 20));
        let sources = [
            Source {
                split: 1,
                channel: "a",
                messages: SourceMessages::Some(vec![a1.clone(), a2.clone()]),
            },
            Source {
                split: 2,
                channel: "b",
                messages: SourceMessages::Some(vec![b1.clone()]),
            },
            Source {
                split: 3,
                channel: "a",
                messages: SourceMessages::Some(vec![a1.clone(), a2.clone()]),
            },
        ];
        let ids: Vec<_> = build_snapshot(&sources)
            .into_iter()
            .map(|m| m.id.clone().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["1", "3", "2"]);
    }

    #[test]
    fn opens_with_a_title_and_query() {
        let a1 = msg("forsen", "1", 10);
        let mut popups = SearchPopups::default();
        popups.open(
            &[Source {
                split: 1,
                channel: "forsen",
                messages: SourceMessages::Some(vec![a1.clone()]),
            }],
            "  from:x ",
        );
        let p = &popups.popups[0];
        assert_eq!(p.title, "Searching in forsen's history");
        assert_eq!(p.query, "from:x");
        assert_eq!(p.snapshot.messages.len(), 1);
        assert_eq!(p.view.search, Some(false));
    }

    #[test]
    fn several_channels_share_their_messages() {
        let (a1, a2, b1) = (msg("a", "1", 10), msg("a", "2", 30), msg("b", "3", 20));
        let mut popups = SearchPopups::default();
        popups.open(
            &[
                Source {
                    split: 1,
                    channel: "a",
                    messages: SourceMessages::Some(vec![a1.clone(), a2.clone()]),
                },
                Source {
                    split: 2,
                    channel: "b",
                    messages: SourceMessages::Some(vec![b1.clone()]),
                },
            ],
            "",
        );
        let p = &popups.popups[0];
        assert_eq!(p.view.search, Some(true));
        let shown: Vec<_> = p.snapshot.messages.iter().collect();
        assert_eq!(shown.len(), 3);
        for (shown, source) in shown.iter().zip([&a1, &b1, &a2]) {
            assert!(Arc::ptr_eq(shown, source));
        }
    }
}
