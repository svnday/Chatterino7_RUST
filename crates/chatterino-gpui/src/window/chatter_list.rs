//! The chatter list (`ChatterListWidget`), in a window of its own: the
//! channel's broadcaster, moderators, VIPs and chatters, with a search
//! box. A double click opens the user's card. What is loaded is
//! `chatterino_session::chatter_list`, as in the egui renderer.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use chatterino_core::chatter_list::{self, Row};
use chatterino_core::layout::SplitId;
use chatterino_session::chatter_list::{Request, load};
use gpui::{
    AnyElement, Context, Entity, Focusable, ListAlignment, ListState, MouseButton, MouseDownEvent,
    SharedString, Subscription, WeakEntity, Window, div, prelude::*, px,
};

use super::ChatWindow;
use super::dialogs::Dialog;
use crate::input::{Cancelled, ChatInput, InputEvent};
use crate::message::theme_color;

const LIST_SIZE: (f32, f32) = (300.0, 500.0);
const ROW_HEIGHT: f32 = 20.0;

pub(super) struct ChatterListDialog {
    request: Request,
    /// `None` while loading.
    rows: Option<Vec<Row>>,
    loaded: Receiver<Vec<Row>>,
    query: Entity<ChatInput>,
    /// What is shown: the rows, or the names matching the query.
    shown: Arc<Vec<Row>>,
    list: ListState,
    /// The query `shown` is for, and whether the rows had loaded.
    shown_for: Option<(String, bool)>,
    focus: bool,
    _events: [Subscription; 2],
}

impl ChatterListDialog {
    pub(super) fn title(&self) -> String {
        format!("Chatter List - {}", self.request.channel)
    }
}

impl ChatWindow {
    /// `Split::openChatterList`: the chatters of the channel `split`
    /// shows (a multi split's selected one).
    // Reached from the hotkeys and the split menu.
    #[allow(dead_code)]
    pub fn open_chatter_list(&mut self, split: SplitId, cx: &mut Context<Self>) {
        let Some(name) = self
            .session
            .layout
            .windows
            .iter()
            .flat_map(|window| &window.tabs)
            .flat_map(|tab| tab.splits.splits())
            .find(|s| s.id == split)
            .filter(|s| matches!(s.kind.as_str(), "twitch" | "multi"))
            .and_then(super::split_channel_name)
        else {
            return;
        };
        let Some(request) = Request::new(&self.session, &name, split) else {
            return;
        };
        let (tx, loaded) = channel();
        let rows = if request.may_list() {
            let (helix, repaint, req) = (
                self.session.helix.clone(),
                self.session.repaint.clone(),
                request.clone(),
            );
            self.session.runtime.spawn(async move {
                let rows = load(&helix, &req).await;
                let _ = tx.send(rows);
                repaint.request_repaint();
            });
            None
        } else {
            Some(chatter_list::no_access_rows())
        };
        let id = self.dialogs.next_id();
        let colors = self.input_colors();
        let query = cx.new(|cx| ChatInput::new(colors, cx));
        let edited = cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if *event == InputEvent::Edited {
                cx.notify();
            }
        });
        // The "delete" popup hotkey (Escape) closes it.
        let cancelled = cx.subscribe(&query, move |this, _, _: &Cancelled, cx| {
            this.close_dialog(id, cx);
        });
        let dialog = ChatterListDialog {
            request,
            rows,
            loaded,
            query,
            shown: Arc::default(),
            list: ListState::new(0, ListAlignment::Top, px(200.0)),
            shown_for: None,
            focus: true,
            _events: [edited, cancelled],
        };
        self.open_dialog(id, Dialog::ChatterList(Box::new(dialog)), LIST_SIZE, cx);
    }

    /// Takes the chatter lists that finished loading.
    pub(super) fn poll_chatter_lists(&mut self) {
        for open in self.dialogs.open.values_mut() {
            if let Dialog::ChatterList(list) = &mut open.dialog
                && let Ok(rows) = list.loaded.try_recv()
            {
                list.rows = Some(rows);
            }
        }
    }

    pub(super) fn render_chatter_list(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Dialog::ChatterList(list)) = self.dialogs.get_mut(id) else {
            return div().into_any_element();
        };
        let query = list.query.read(cx).text().to_owned();
        let key = (query.clone(), list.rows.is_some());
        if list.shown_for.as_ref() != Some(&key) {
            list.shown = Arc::new(match &list.rows {
                None => Vec::new(),
                Some(rows) if query.is_empty() => rows.clone(),
                Some(rows) => chatter_list::search(rows, &query)
                    .into_iter()
                    .map(Row::User)
                    .collect(),
            });
            list.list.reset(list.shown.len());
            list.shown_for = Some(key);
        }
        if std::mem::take(&mut list.focus) {
            window.focus(&list.query.focus_handle(cx), cx);
        }
        let Some(Dialog::ChatterList(list)) = self.dialogs.open.get(&id).map(|o| &o.dialog) else {
            return div().into_any_element();
        };
        let border = theme_color(self.theme.splits.header.border);
        let input = div()
            .flex_none()
            .relative()
            .m(px(6.0))
            .px(px(6.0))
            .py(px(4.0))
            .border_1()
            .border_color(border)
            .bg(theme_color(self.theme.splits.input.background))
            .child(list.query.clone())
            .when(query.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(6.0))
                        .top(px(4.0))
                        .text_color(theme_color(
                            self.theme.messages.text_colors.chat_placeholder,
                        ))
                        .child("Search User..."),
                )
            });
        let texts: Vec<SharedString> = list
            .shown
            .iter()
            .filter_map(|row| match row {
                Row::Text(text) => Some(SharedString::from(text.clone())),
                _ => None,
            })
            .collect();
        let body = if list.rows.is_none() {
            div().px(px(8.0)).child("Loading...").into_any_element()
        } else if !texts.is_empty() {
            // An error or the note for non-moderators: wrapped lines, not
            // a list of names.
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(8.0))
                .children(texts)
                .into_any_element()
        } else {
            // The rows are made from what the closure holds, without
            // reaching into the `ChatWindow` for each.
            let this = cx.weak_entity();
            let rows = list.shown.clone();
            let (split, channel) = (list.request.split, list.request.channel.clone());
            let colors = RowColors {
                accent: theme_color(self.theme.messages.text_colors.link),
                hover: theme_color(self.theme.splits.header.border),
            };
            div()
                .id(("chatter-list", id))
                .flex_1()
                .overflow_hidden()
                .child(
                    gpui::list(list.list.clone(), move |index, _, _| {
                        let Some(row) = rows.get(index) else {
                            return div().into_any_element();
                        };
                        chatter_row(index, row, colors, &this, split, &channel)
                    })
                    .size_full(),
                )
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.0))
            .bg(theme_color(self.theme.window.background))
            .text_color(theme_color(self.theme.window.text))
            .child(input)
            .child(body)
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct RowColors {
    accent: gpui::Rgba,
    hover: gpui::Rgba,
}

/// One line of the list; a double click on a name opens its card.
fn chatter_row(
    index: usize,
    row: &Row,
    colors: RowColors,
    this: &WeakEntity<ChatWindow>,
    split: SplitId,
    channel: &str,
) -> AnyElement {
    let line = div()
        .id(("chatter", index))
        .h(px(ROW_HEIGHT))
        .line_height(px(ROW_HEIGHT))
        .px(px(6.0))
        // Not a flex row: in a dialog's list, one got no mouse events.
        .whitespace_nowrap();
    match row {
        Row::Label(text) => line
            .text_color(colors.accent)
            .child(SharedString::from(text.clone())),
        Row::Blank => line,
        Row::User(user) | Row::Text(user) => {
            let hover = colors.hover;
            let line = line
                .hover(move |s| s.bg(hover))
                .child(SharedString::from(user.clone()));
            if user.is_empty() {
                line
            } else {
                // `ChatterListWidget::userClicked`.
                let (this, user, channel) = (this.clone(), user.clone(), channel.to_owned());
                line.on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        let _ = this.update(cx, |this, cx| {
                            this.open_user_card(split, &user, &channel, cx);
                        });
                    }
                })
            }
        }
    }
    .into_any_element()
}
