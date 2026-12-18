//! Selecting chat text with the mouse and copying it
//! (`ChannelView`'s selection, `MessageLayoutContainer::getSelectedText`).
//!
//! The selection runs between two places in the chat, each before one
//! item (a word, an emote, a badge) of one message's row; whole items
//! are selected. Rows report where their items are when they are laid
//! out, which is how the pointer finds its place.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use chatterino_core::layout::SplitId;
use gpui::{Bounds, ClipboardItem, Context, Pixels, Point};

use super::{ChatWindow, split_channel_name};
use crate::message::{Assets, OnLayout, row_texts};

/// Before item `item` of message `seq`'s row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    seq: u64,
    item: usize,
}

pub(super) struct Selection {
    pub(super) split: SplitId,
    /// Where the mouse went down and where it is now.
    anchor: Place,
    head: Place,
    /// The button is still held.
    dragging: bool,
}

impl Selection {
    fn ends(&self) -> (Place, Place) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The selected items of message `seq`'s row.
    fn items(&self, seq: u64) -> Option<Range<usize>> {
        let (from, to) = self.ends();
        if seq < from.seq || seq > to.seq {
            return None;
        }
        let start = if seq == from.seq { from.item } else { 0 };
        let end = if seq == to.seq { to.item } else { usize::MAX };
        (start < end).then_some(start..end)
    }
}

/// Where each visible row's items were drawn last, by split and message.
pub(super) type Layouts = Rc<RefCell<HashMap<(SplitId, u64), Vec<Bounds<Pixels>>>>>;

/// How many of a row's items lie before `point`: those on the lines
/// above it, and those on its line whose middle is left of it.
fn items_before(items: &[Bounds<Pixels>], point: Point<Pixels>) -> usize {
    // The point's line ends where the first item reaching below it
    // ends: the items of a line share their bottom edge.
    let Some(line) = items
        .iter()
        .map(Bounds::bottom)
        .find(|bottom| *bottom > point.y)
    else {
        return items.len();
    };
    let half = Pixels::from(0.5);
    items
        .iter()
        .filter(|item| {
            let bottom = item.bottom();
            bottom < line - half || (bottom <= line + half && item.center().x <= point.x)
        })
        .count()
}

/// The place in the chat at `point`, among `rows` (message and item
/// boxes, top to bottom).
fn place_at(rows: &[(u64, &[Bounds<Pixels>])], point: Point<Pixels>) -> Option<Place> {
    let bottom = |items: &[Bounds<Pixels>]| {
        items
            .iter()
            .map(Bounds::bottom)
            .fold(Pixels::ZERO, Pixels::max)
    };
    // The first row that reaches below the point; under them all, the
    // end of the last.
    let (seq, items) = rows
        .iter()
        .find(|(_, items)| bottom(items) > point.y)
        .or(rows.last())?;
    Some(Place {
        seq: *seq,
        item: items_before(items, point),
    })
}

impl ChatWindow {
    /// Where `split`'s rows report their layout.
    pub(super) fn on_layout(&self, split: SplitId) -> OnLayout {
        let layouts = self.layouts.clone();
        Rc::new(move |seq, bounds| {
            layouts.borrow_mut().insert((split, seq), bounds);
        })
    }

    /// The selected items of message `seq` in `split`.
    pub(super) fn selected_items(&self, split: SplitId, seq: u64) -> Option<Range<usize>> {
        self.selection
            .as_ref()
            .filter(|selection| selection.split == split)?
            .items(seq)
    }

    fn place_in(&self, split: SplitId, point: Point<Pixels>) -> Option<Place> {
        let layouts = self.layouts.borrow();
        // Only the rows on screen now: the list's order is the order
        // of their messages.
        let view = self.splits.get(&split)?;
        let mut rows: Vec<(u64, &[Bounds<Pixels>])> = layouts
            .iter()
            .filter(|((id, seq), items)| {
                *id == split && !items.is_empty() && view.index.find(*seq).is_some()
            })
            .map(|((_, seq), items)| (*seq, items.as_slice()))
            .collect();
        rows.sort_by(|a, b| {
            let top = |items: &[Bounds<Pixels>]| items.first().map(|item| item.top());
            top(a.1)
                .partial_cmp(&top(b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        place_at(&rows, point)
    }

    /// The mouse went down in `split`'s chat.
    pub(super) fn selection_start(
        &mut self,
        split: SplitId,
        point: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.place_in(split, point).map(|place| Selection {
            split,
            anchor: place,
            head: place,
            dragging: true,
        });
        cx.notify();
    }

    /// The mouse moved with the button held.
    pub(super) fn selection_drag(
        &mut self,
        split: SplitId,
        point: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let place = self.place_in(split, point);
        if let Some(selection) = &mut self.selection
            && selection.split == split
            && selection.dragging
            && let Some(place) = place
            && selection.head != place
        {
            selection.head = place;
            cx.notify();
        }
    }

    /// The button came up: a click that selected nothing clears.
    pub(super) fn selection_end(&mut self, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.selection {
            selection.dragging = false;
            if selection.is_empty() {
                self.selection = None;
            }
            cx.notify();
        }
    }

    /// Rows that are no longer drawn are forgotten; called before the
    /// visible ones report again.
    pub(super) fn forget_layouts(&self) {
        self.layouts.borrow_mut().clear();
    }

    /// The selected text: the items of a message joined by spaces, one
    /// message per line.
    pub(super) fn selected_text(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let selection = self.selection.as_ref().filter(|s| !s.is_empty())?;
        let split = selection.split;
        let (from, to) = selection.ends();
        let channel_name = self
            .session
            .layout
            .windows
            .iter()
            .flat_map(|window| &window.tabs)
            .flat_map(|tab| tab.splits.splits())
            .find(|s| s.id == split)
            .and_then(split_channel_name)?;
        let on_action = Self::on_action(split, cx);
        let view = self.splits.get(&split)?;
        let channel = self.session.state.channel(&channel_name)?;
        let first = view.index.find(from.seq)?;
        let last = view.index.find(to.seq)?;
        let mut lines = Vec::new();
        for index in first..=last {
            let seq = view.index.seq(index);
            let Some(message) = view.index.message(channel, index) else {
                continue;
            };
            let Some(range) = selection.items(seq) else {
                continue;
            };
            let mut assets = Assets {
                on_action: &on_action,
                on_layout: None,
                selection: None,
                can_reply: false,
                images: &mut self.images,
                badges: &self.session.emotes.badges,
                channel: &channel_name,
            };
            let texts = row_texts(&message, &self.style, &mut assets);
            let end = range.end.min(texts.len());
            let start = range.start.min(end);
            let line: Vec<String> = texts[start..end].iter().flatten().cloned().collect();
            if !line.is_empty() {
                lines.push(line.join(" "));
            }
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Ctrl+C with nothing selected in the input: the chat's selection.
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, size};

    use super::*;

    fn item(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// Two lines: three words, then an emote taller than the word after
    /// it (both end at the same bottom edge).
    fn row() -> Vec<Bounds<Pixels>> {
        vec![
            item(0.0, 0.0, 40.0, 20.0),
            item(45.0, 0.0, 40.0, 20.0),
            item(90.0, 0.0, 40.0, 20.0),
            item(0.0, 20.0, 30.0, 30.0),
            item(35.0, 30.0, 40.0, 20.0),
        ]
    }

    #[test]
    fn the_pointer_finds_its_item() {
        let row = row();
        let at = |x: f32, y: f32| items_before(&row, point(px(x), px(y)));
        assert_eq!(at(5.0, 10.0), 0);
        // Past a word's middle counts it.
        assert_eq!(at(30.0, 10.0), 1);
        assert_eq!(at(200.0, 10.0), 3);
        // Beside the tall emote, above the short word next to it.
        assert_eq!(at(60.0, 25.0), 5);
        assert_eq!(at(40.0, 25.0), 4);
        assert_eq!(at(5.0, 45.0), 3);
        // Under the row: all of it.
        assert_eq!(at(5.0, 80.0), 5);
    }

    #[test]
    fn rows_are_found_top_to_bottom() {
        let first = row();
        let second = vec![item(0.0, 50.0, 40.0, 20.0)];
        let rows = [(7, first.as_slice()), (9, second.as_slice())];
        let at = |x: f32, y: f32| place_at(&rows, point(px(x), px(y)));
        assert_eq!(at(30.0, 10.0), Some(Place { seq: 7, item: 1 }));
        assert_eq!(at(30.0, 60.0), Some(Place { seq: 9, item: 1 }));
        // Below everything: the end of the last row.
        assert_eq!(at(0.0, 500.0), Some(Place { seq: 9, item: 1 }));
        assert_eq!(place_at(&[], point(px(0.0), px(0.0))), None);
    }

    #[test]
    fn a_selection_covers_whole_rows_between_its_ends() {
        let selection = Selection {
            split: 1,
            anchor: Place { seq: 9, item: 2 },
            head: Place { seq: 7, item: 1 },
            dragging: false,
        };
        assert_eq!(selection.items(6), None);
        assert_eq!(selection.items(7), Some(1..usize::MAX));
        assert_eq!(selection.items(8), Some(0..usize::MAX));
        assert_eq!(selection.items(9), Some(0..2));
        assert_eq!(selection.items(10), None);
    }
}
