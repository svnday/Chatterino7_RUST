//! The text box under a split's chat.
//!
//! Ported from `widgets/splits/SplitInput.cpp`, the completion parts of
//! `widgets/helper/ResizingTextEdit.cpp`,
//! `widgets/splits/InputCompletionPopup.cpp` and the default "Split input
//! box" hotkeys in `HotkeyController.cpp`:
//!
//! | Keys                              | Action                        |
//! | --------------------------------- | ----------------------------- |
//! | Enter, Shift+Enter                | send message                  |
//! | Ctrl+Enter, Ctrl+Shift+Enter      | send message and keep text    |
//! | Up / Down                         | previous / next sent message  |
//! | Tab / Shift+Tab                   | complete emote, user, command |
//! | Ctrl+E                            | open the emote picker         |
//! | Escape                            | cancel the reply              |
//! | Ctrl+Up / Ctrl+Down               | reply to an older / newer one |
//!
//! Replying (`setReply`) puts `@name ` in front of the text and shows
//! "Replying to @name" above the box; deleting the `@name` ends the reply.
//! In a reply thread popup the box replies without the prefix.
//!
//! While the `:emote` / `@user` popup is open, Up/Down pick a row,
//! Enter/Tab insert it and Escape closes it. Pasted newlines are kept while
//! editing and become spaces on send.

use chatterino_core::completion::{
    self, CommandItem, CompletionKind, CompletionSettings, CompletionSources, PopupItem,
    TabCompletion,
};
use chatterino_core::input_history::InputHistory;
use chatterino_core::{Channel, Message};
use chatterino_settings::enums::MessageOverflow;
use eframe::egui::{self, Key, Modifiers, vec2};

use crate::emote_popup::EmotePopup;
use crate::images::ImageStore;

/// `TWITCH_MESSAGE_LIMIT`, in characters.
pub const TWITCH_MESSAGE_LIMIT: usize = 500;

/// How the box looks, from the settings (`showMessageLength`,
/// `showSendButton`, `messageOverflow`) and the theme.
#[derive(Clone, Copy)]
pub struct InputStyle {
    pub show_length: bool,
    pub show_send_button: bool,
    pub overflow: MessageOverflow,
    /// The `@name ` of an inline reply (`messages.textColors.chatPlaceholder`).
    pub reply_prefix: egui::Color32,
}

impl Default for InputStyle {
    fn default() -> Self {
        Self {
            show_length: false,
            show_send_button: false,
            overflow: MessageOverflow::Highlight,
            reply_prefix: egui::Color32::GRAY,
        }
    }
}

/// Character ranges of `text` that get their own color: the greyed reply
/// prefix and, in "highlight" mode, everything past the message limit
/// (`SplitInput::updateTextEditPalette`'s extra selections).
fn color_spans(
    text: &str,
    reply_prefix: Option<&str>,
    overflow: MessageOverflow,
) -> Vec<(std::ops::Range<usize>, SpanKind)> {
    let mut spans = Vec::new();
    let chars = text.chars().count();
    let mut prefix_end = 0;
    if let Some(prefix) = reply_prefix
        && (text == prefix || text.starts_with(&format!("{prefix} ")))
    {
        prefix_end = chars.min(prefix.chars().count() + 1);
        spans.push((0..prefix_end, SpanKind::ReplyPrefix));
    }
    if overflow == MessageOverflow::Highlight && chars > TWITCH_MESSAGE_LIMIT {
        spans.push((
            TWITCH_MESSAGE_LIMIT.max(prefix_end)..chars,
            SpanKind::Overflow,
        ));
    }
    spans
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpanKind {
    ReplyPrefix,
    Overflow,
}

/// What the user asked the input box to do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    /// Send the text; with `keep_input` the text stays in the box.
    Send { keep_input: bool },
    /// `selectReplyTarget`: reply to the next older (or newer) message.
    SelectReplyTarget { older: bool },
}

/// The message a reply goes to (`replyTarget_`).
#[derive(Debug, Clone, PartialEq)]
pub struct ReplyTarget {
    pub id: String,
    pub display_name: String,
    /// Shown above the box.
    pub message: Message,
}

impl ReplyTarget {
    pub fn new(message: &Message) -> Option<Self> {
        Some(Self {
            id: message.id.clone()?.to_string(),
            display_name: message.display_name.to_string(),
            message: message.clone(),
        })
    }

    pub fn prefix(&self) -> String {
        format!("@{}", self.display_name)
    }
}

/// What completion can draw from, for the split's channel.
pub struct CompletionInput<'a> {
    pub channel: &'a Channel,
    pub commands: &'a [CommandItem],
    pub settings: CompletionSettings,
    pub images: &'a mut ImageStore,
    /// `/emotes/favouriteEmotes`, for the emote picker.
    pub favourites: &'a mut Vec<String>,
}

/// The open `:emote` / `@user` popup.
struct Popup {
    kind: CompletionKind,
    items: Vec<PopupItem>,
    selected: usize,
}

#[derive(Default)]
pub struct SplitInput {
    pub text: String,
    history: InputHistory,
    /// A running Tab completion (`completionInProgress_`).
    tab: Option<TabCompletion>,
    popup: Option<Popup>,
    /// Text and cursor at the end of the last frame, to notice edits.
    last: Option<(String, usize)>,
    emote_popup: EmotePopup,
    reply: Option<ReplyTarget>,
    /// The text box's id, from the last frame.
    id: Option<egui::Id>,
    /// A reply thread popup's box (`enableInlineReplying_` off): no `@name`
    /// prefix, no reply bar, and Escape doesn't cancel the reply.
    in_thread_popup: bool,
    /// Set by the app before each frame.
    pub style: InputStyle,
    /// The reply was picked with Ctrl+Up/Down (`replyNavigationTarget_`),
    /// so the chat outlines it.
    navigated: bool,
}

impl SplitInput {
    /// A reply thread popup's box (`enableInlineReplying` off).
    pub fn for_thread_popup() -> Self {
        Self {
            in_thread_popup: true,
            ..Self::default()
        }
    }

    /// Puts the keyboard focus in the box.
    pub fn focus(&self, ctx: &egui::Context) {
        if let Some(id) = self.id {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    /// Draws the text box and handles its hotkeys.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        hint: &str,
        mut completion: Option<CompletionInput<'_>>,
    ) -> Option<InputAction> {
        let ctx = ui.ctx().clone();
        self.id = Some(id);
        let focused = ctx.memory(|m| m.has_focus(id));
        let mut action = None;
        if focused {
            action = self.handle_keys(ui, id, completion.as_mut());
        } else {
            self.popup = None;
        }
        if self.reply_bar(ui) {
            self.set_reply(&ctx, None);
        }

        let mut open_picker = false;
        let style = self.style;
        let reply_prefix = self
            .reply
            .as_ref()
            .filter(|_| !self.in_thread_popup)
            .map(ReplyTarget::prefix);
        let mut send_clicked = false;
        let response = ui
            .horizontal(|ui| {
                let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                    let text = text.as_str();
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let normal = ui.visuals().text_color();
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = wrap;
                    let byte = |char_index: usize| {
                        text.char_indices()
                            .nth(char_index)
                            .map_or(text.len(), |(b, _)| b)
                    };
                    let mut at = 0;
                    let mut push = |job: &mut egui::text::LayoutJob, to: usize, color| {
                        if to > at {
                            job.append(
                                &text[at..to],
                                0.0,
                                egui::TextFormat::simple(font.clone(), color),
                            );
                            at = to;
                        }
                    };
                    for (range, kind) in color_spans(text, reply_prefix.as_deref(), style.overflow)
                    {
                        push(&mut job, byte(range.start), normal);
                        let color = match kind {
                            SpanKind::ReplyPrefix => style.reply_prefix,
                            SpanKind::Overflow => egui::Color32::RED,
                        };
                        push(&mut job, byte(range.end), color);
                    }
                    push(&mut job, text.len(), normal);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let reserved = 28.0
                    + if style.show_send_button { 48.0 } else { 0.0 }
                    + if style.show_length { 36.0 } else { 0.0 };
                let response = ui.add(
                    egui::TextEdit::multiline(&mut self.text)
                        .id(id)
                        .hint_text(hint)
                        .desired_rows(1)
                        .desired_width(ui.available_width() - reserved)
                        .layouter(&mut layouter)
                        .lock_focus(true)
                        .return_key(None),
                );
                // `ui_.textEditLength`: red past the limit.
                let length = self.text.trim().chars().count();
                if style.show_length && length > 0 {
                    let mut label = egui::RichText::new(length.to_string()).small();
                    label = if length > TWITCH_MESSAGE_LIMIT {
                        label.color(egui::Color32::RED)
                    } else {
                        label.weak()
                    };
                    ui.label(label);
                }
                // `ui_.sendButton`.
                if style.show_send_button && ui.button("SEND").clicked() {
                    send_clicked = true;
                }
                // The emote button (`ui_.emoteButton`).
                if ui
                    .add(egui::Button::new("☺").frame(false))
                    .on_hover_text("Emotes (Ctrl+E)")
                    .clicked()
                {
                    open_picker = true;
                }
                response
            })
            .inner;
        if open_picker {
            self.emote_popup.open();
        }
        if send_clicked {
            action = Some(InputAction::Send { keep_input: false });
        }

        // Typing or moving the cursor ends a Tab completion and updates the
        // popup (`onTextChanged`, `onCursorPositionChanged`).
        let cursor_now = cursor(&ctx, id).unwrap_or_else(|| self.text.chars().count());
        let now = (self.text.clone(), cursor_now);
        if self.last.as_ref() != Some(&now) {
            self.tab = None;
            self.last = Some(now);
            self.check_reply_prefix();
            if let Some(c) = completion.as_ref() {
                self.update_popup(c);
            }
        }

        if focused && let (Some(c), Some(_)) = (completion.as_mut(), self.popup.as_ref()) {
            self.draw_popup(ui, id, response.rect, c);
        }

        if let Some(c) = completion.as_mut()
            && let Some(name) = self.emote_popup.show(
                &ctx,
                id.with("emote-popup"),
                c.channel,
                c.favourites,
                c.images,
            )
        {
            let at = cursor(&ctx, id).unwrap_or_else(|| self.text.chars().count());
            let (text, new_cursor) =
                chatterino_core::emote_popup::insert_emote(&self.text, at, &name);
            self.text = text;
            self.set_text_cursor(&ctx, id, new_cursor);
        }
        // `shouldPreventInput` (`editTextChanged`): text past the limit is
        // cut off and the cursor moves to the end.
        if style.overflow == MessageOverflow::Prevent
            && self.text.chars().count() > TWITCH_MESSAGE_LIMIT
        {
            self.text = self.text.chars().take(TWITCH_MESSAGE_LIMIT).collect();
            self.set_text_cursor(&ctx, id, TWITCH_MESSAGE_LIMIT);
        }
        action
    }

    fn handle_keys(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        completion: Option<&mut CompletionInput<'_>>,
    ) -> Option<InputAction> {
        let ctx = ui.ctx().clone();
        let mut action = None;

        // The popup sees keys first (`InputCompletionPopup::eventFilter`).
        if let Some(popup) = self.popup.as_mut().filter(|p| !p.items.is_empty()) {
            let n = popup.items.len();
            let (up, down, accept, close) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::Enter)
                        || i.consume_key(Modifiers::NONE, Key::Tab),
                    i.consume_key(Modifiers::NONE, Key::Escape),
                )
            });
            if up {
                popup.selected = (popup.selected + n - 1) % n;
            }
            if down {
                popup.selected = (popup.selected + 1) % n;
            }
            if close {
                self.popup = None;
            } else if accept {
                if let Some(c) = completion.as_deref() {
                    self.accept_popup(&ctx, id, c.settings);
                }
                return None;
            }
        }

        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E)) {
            self.emote_popup.open();
        }

        // cancelReply; disabled in reply thread popups.
        if self.reply.is_some()
            && !self.in_thread_popup
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.set_reply(&ctx, None);
        }
        // selectReplyTarget (Ctrl+Up / Ctrl+Down), before plain Up/Down.
        let (older, newer) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::ArrowUp),
                i.consume_key(Modifiers::COMMAND, Key::ArrowDown),
            )
        });
        if (older || newer) && !self.in_thread_popup {
            return Some(InputAction::SelectReplyTarget { older });
        }

        // Tab / Shift+Tab without Ctrl (`ResizingTextEdit::keyPressEvent`).
        let (tab, backtab) = ui.input_mut(|i| {
            let backtab = i.consume_key(Modifiers::SHIFT, Key::Tab);
            (i.consume_key(Modifiers::NONE, Key::Tab), backtab)
        });
        if (tab || backtab)
            && let Some(c) = completion
        {
            self.tab_complete(&ctx, id, c, tab);
        }

        ui.input_mut(|i| {
            // Ctrl first: consume_key ignores extra Shift, not extra Ctrl.
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                action = Some(InputAction::Send { keep_input: true });
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                action = Some(InputAction::Send { keep_input: false });
            }
        });
        let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
        let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
        let step = if up {
            self.history.previous(&self.text)
        } else if down {
            self.history.next(&self.text)
        } else {
            None
        };
        if let Some(step) = step {
            if let Some(text) = step.text {
                self.text = text;
                self.tab = None;
            }
            if step.cursor_to_end {
                self.popup = None;
                self.set_text_cursor(&ctx, id, self.text.chars().count());
            }
        }
        action
    }

    fn tab_complete(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        c: &mut CompletionInput<'_>,
        forward: bool,
    ) {
        let cursor = cursor(ctx, id).unwrap_or_else(|| self.text.chars().count());
        match self.tab.as_mut() {
            Some(tab) => tab.step(forward),
            None => {
                let (query, _) = completion::text_under_cursor(&self.text, cursor);
                if query.chars().count() <= 1 {
                    return;
                }
                let sources = CompletionSources {
                    channel: c.channel,
                    commands: c.commands,
                    settings: c.settings,
                };
                let first = completion::is_first_word(&self.text, cursor, &self.ignored_prefix());
                let completions = completion::tab_completions(&query, first, &sources);
                // An empty list still counts as a completion in progress.
                self.tab = Some(TabCompletion {
                    completions,
                    row: 0,
                });
            }
        }
        let Some(current) = self.tab.as_ref().and_then(|t| t.current()) else {
            return;
        };
        let (text, new_cursor) = completion::insert_tab_completion(&self.text, cursor, current);
        self.text = text;
        self.popup = None;
        self.set_text_cursor(ctx, id, new_cursor);
    }

    /// Inserts the selected popup row, then lets Tab keep cycling through
    /// the popup's rows (`SplitInput::showCompletionPopup`'s input action).
    fn accept_popup(&mut self, ctx: &egui::Context, id: egui::Id, settings: CompletionSettings) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        let Some(item) = popup.items.get(popup.selected) else {
            return;
        };
        let cursor = cursor(ctx, id).unwrap_or_else(|| self.text.chars().count());
        let first = completion::is_first_word(&self.text, cursor, &self.ignored_prefix());
        let continued = completion::popup_as_tab_completions(
            popup.kind,
            &popup.items,
            popup.selected,
            first,
            settings.mention_users_with_comma,
        );
        if let Some((text, new_cursor)) = completion::insert_popup_completion(
            &self.text,
            cursor,
            &item.insertion,
            first,
            settings.mention_users_with_comma,
        ) {
            self.text = text;
            self.set_text_cursor(ctx, id, new_cursor);
        }
        self.tab = continued.map(|(completions, row)| TabCompletion { completions, row });
    }

    /// `SplitInput::updateCompletionPopup`.
    fn update_popup(&mut self, c: &CompletionInput<'_>) {
        if self.tab.is_some() {
            self.popup = None;
            return;
        }
        let cursor = self.last.as_ref().map_or(0, |(_, c)| *c);
        let Some((kind, query)) = completion::popup_query(&self.text, cursor, &c.settings) else {
            self.popup = None;
            return;
        };
        let items = completion::popup_completions(kind, &query, c.channel, &c.settings);
        self.popup = Some(Popup {
            kind,
            items,
            selected: 0,
        });
    }

    fn draw_popup(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        input_rect: egui::Rect,
        c: &mut CompletionInput<'_>,
    ) {
        let Some(popup) = self.popup.as_mut() else {
            return;
        };
        if popup.items.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let time = ctx.input(|i| i.time);
        let width = input_rect.width().min(300.0);
        let row_height = 28.0;
        let height = (popup.items.len() as f32 * row_height).min(row_height * 8.0) + 8.0;
        // Centered above the input box, like the C++ popup.
        let pos = egui::pos2(
            input_rect.center().x - width / 2.0,
            input_rect.min.y - height - 4.0,
        );
        let mut clicked = None;
        egui::Area::new(id.with("completion-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width - 12.0);
                    egui::ScrollArea::vertical()
                        .max_height(height - 8.0)
                        .show(ui, |ui| {
                            for (i, item) in popup.items.iter().enumerate() {
                                let selected = i == popup.selected;
                                let response = ui
                                    .horizontal(|ui| {
                                        ui.set_min_height(row_height - 4.0);
                                        if let Some(emote) = &item.emote {
                                            let size = vec2(row_height - 6.0, row_height - 6.0);
                                            match emote
                                                .images
                                                .best_for(ppp)
                                                .and_then(|img| c.images.get(&img.url))
                                            {
                                                Some(img) => {
                                                    let aspect = img.size[0] as f32
                                                        / img.size[1].max(1) as f32;
                                                    let size = vec2(size.y * aspect, size.y);
                                                    ui.image((img.frame_at(time), size));
                                                }
                                                None => {
                                                    ui.allocate_space(size);
                                                }
                                            }
                                        }
                                        ui.selectable_label(selected, &item.text)
                                    })
                                    .inner;
                                if selected {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    clicked = Some(i);
                                }
                            }
                        });
                });
            });
        if let Some(i) = clicked {
            popup.selected = i;
            self.accept_popup(&ctx, id, c.settings);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }

    /// The text to send: newlines become spaces, like `handleSendMessage`,
    /// and a reply's `@name ` prefix is left out.
    pub fn message(&self) -> String {
        let mut text = self.text.as_str();
        if let Some(reply) = self.reply.as_ref().filter(|_| !self.in_thread_popup) {
            // Removes "@name" (as many characters), then one space.
            let skip = reply.display_name.chars().count() + 1;
            let at = text.char_indices().nth(skip).map_or(text.len(), |(i, _)| i);
            text = &text[at..];
            text = text.strip_prefix(' ').unwrap_or(text);
        }
        text.replace('\n', " ")
    }

    /// Whether the "Replying to" bar is shown above the box.
    pub fn has_reply_bar(&self) -> bool {
        self.reply.is_some() && !self.in_thread_popup
    }

    /// The message a send replies to.
    pub fn reply_target(&self) -> Option<&ReplyTarget> {
        self.reply.as_ref()
    }

    /// The reply target picked with the reply navigation hotkeys.
    pub fn navigation_target(&self) -> Option<&ReplyTarget> {
        self.reply.as_ref().filter(|_| self.navigated)
    }

    /// `setReply` from `selectReplyTarget`: the chat outlines it.
    pub fn set_navigated_reply(&mut self, ctx: &egui::Context, target: Option<ReplyTarget>) {
        self.set_reply(ctx, target);
        self.navigated = self.reply.is_some();
    }

    /// `setIgnoredCompletionPrefix`: `@name ` while replying inline.
    fn ignored_prefix(&self) -> String {
        match &self.reply {
            Some(reply) if !self.in_thread_popup => format!("{} ", reply.prefix()),
            _ => String::new(),
        }
    }

    /// The text box's id, once it has been drawn.
    pub fn text_id(&self) -> Option<egui::Id> {
        self.id
    }

    /// `SplitInput::setReply`: replaces the old reply's `@name` with the new
    /// one's, or removes it when `target` is `None`.
    pub fn set_reply(&mut self, ctx: &egui::Context, target: Option<ReplyTarget>) {
        self.navigated = false;
        let inline = !self.in_thread_popup;
        let id = self.id.unwrap_or(egui::Id::NULL);
        if inline && let Some(old) = &self.reply {
            let prefix = old.prefix();
            let mut plain = self.text.trim().to_owned();
            if plain.starts_with(&prefix) {
                plain.drain(..prefix.len());
            }
            self.text = plain.trim().to_owned();
            self.tab = None;
            let end = self.text.chars().count();
            self.set_text_cursor(ctx, id, end);
        }
        let Some(target) = target else {
            self.reply = None;
            return;
        };
        if inline {
            let mut prefix = target.prefix();
            let mut plain = self.text.trim().to_owned();
            // "@StreamerFan" stays when replying to "@Streamer".
            if let Some(rest) = plain.strip_prefix(&prefix) {
                match rest.chars().next() {
                    None => plain.clear(),
                    Some(',' | ' ') => plain = rest[1..].to_owned(),
                    Some(_) => {}
                }
            }
            if !plain.is_empty() && !plain.starts_with(' ') {
                prefix.push(' ');
            }
            self.text = format!("{prefix}{plain} ");
            self.tab = None;
            let end = self.text.chars().count();
            self.set_text_cursor(ctx, id, end);
        }
        self.reply = Some(target);
    }

    /// Ends an inline reply once the text no longer starts with `@name`
    /// followed by a space or nothing (`SplitInput::updateUi`).
    fn check_reply_prefix(&mut self) {
        if self.in_thread_popup {
            return;
        }
        if let Some(reply) = &self.reply {
            let prefix = reply.prefix();
            let keep = self
                .text
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
            if !keep {
                self.reply = None;
            }
        }
    }

    /// The "Replying to @name" bar with the message and a cancel button,
    /// above the box. Returns whether cancel was clicked.
    fn reply_bar(&self, ui: &mut egui::Ui) -> bool {
        let Some(reply) = self.reply.as_ref().filter(|_| !self.in_thread_popup) else {
            return false;
        };
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Replying to @{}", reply.display_name))
                    .small()
                    .weak(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancel = ui
                    .add(egui::Button::new("✕").frame(false).small())
                    .on_hover_text("Cancel reply")
                    .clicked();
            });
        });
        let m = &reply.message;
        let [r, g, b] = m.name_color;
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Small.resolve(ui.style());
        let sep = if m.is_action { " " } else { ": " };
        job.append(
            &format!("{}{sep}", m.display_name),
            0.0,
            egui::TextFormat::simple(font.clone(), egui::Color32::from_rgb(r, g, b)),
        );
        job.append(
            &m.text,
            0.0,
            egui::TextFormat::simple(font, ui.visuals().text_color()),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: ui.available_width(),
            max_rows: 2,
            break_anywhere: false,
            overflow_character: Some('…'),
        };
        ui.label(job);
        cancel
    }

    /// `postMessageSend`: remembers the message and clears the box unless
    /// the text should be kept.
    pub fn post_message_send(&mut self, message: &str, keep_input: bool) {
        self.history.push(message);
        if !keep_input {
            self.clear();
        }
    }

    /// `clearInput`; an inline reply ends too.
    pub fn clear(&mut self) {
        self.history.clear_draft();
        self.text.clear();
        self.tab = None;
        self.popup = None;
        if !self.in_thread_popup {
            self.reply = None;
        }
    }

    /// Moves the cursor after changing the text ourselves, without that
    /// counting as an edit that ends the completion.
    fn set_text_cursor(&mut self, ctx: &egui::Context, id: egui::Id, char_index: usize) {
        set_cursor(ctx, id, char_index);
        self.last = Some((self.text.clone(), char_index));
    }
}

/// The text cursor of the text box `id`, as a character index.
fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0)
}

/// Puts the text cursor of the text box `id` at a character index.
pub fn set_cursor(ctx: &egui::Context, id: egui::Id, char_index: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let cursor = egui::text::CCursor::new(char_index);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    state.store(ctx, id);
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn greys_the_reply_prefix_and_marks_overflow() {
        let spans = color_spans("@bob hi", Some("@bob"), MessageOverflow::Highlight);
        assert_eq!(spans, [(0..5, SpanKind::ReplyPrefix)]);
        // Only a prefix followed by a space (or alone) counts.
        assert!(color_spans("@bobby hi", Some("@bob"), MessageOverflow::Highlight).is_empty());
        let long = "a".repeat(TWITCH_MESSAGE_LIMIT + 3);
        assert_eq!(
            color_spans(&long, None, MessageOverflow::Highlight),
            [(
                TWITCH_MESSAGE_LIMIT..TWITCH_MESSAGE_LIMIT + 3,
                SpanKind::Overflow
            )]
        );
        assert!(color_spans(&long, None, MessageOverflow::Allow).is_empty());
    }
}
