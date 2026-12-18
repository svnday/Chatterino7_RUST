//! The split header's main menu (`SplitHeader::createMainMenu`) and what
//! its entries and the split hotkeys do in the GPUI window. Which entries
//! there are and most of what they do is shared with egui in
//! `chatterino_session::split_menu`.

use chatterino_core::Message;
use chatterino_core::layout::{Split, SplitId};
use chatterino_core::split_menu::{MenuAction, MenuEntry};
use chatterino_session::split_menu::{SplitCommand, split_channel_name};
use chatterino_settings::hotkeys::Hotkeys;
use gpui::{
    Context, Div, MouseButton, Pixels, Point, SharedString, anchored, deferred, div, prelude::*, px,
};

use super::ChatWindow;
use super::manage::PromptKind;
use crate::message::theme_color;

const MENU_WIDTH: f32 = 230.0;

/// The open menu.
pub(super) struct OpenMenu {
    split: SplitId,
    entries: Vec<MenuEntry>,
    /// Where it opened, in window coordinates.
    at: Point<Pixels>,
    /// The submenu that is unfolded, by its row.
    submenu: Option<usize>,
}

impl ChatWindow {
    /// Opens a split's main menu at `at`: from its "⋮" button or a right
    /// click on the header.
    pub(super) fn open_split_menu(
        &mut self,
        split: SplitId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.split_by_id(split).cloned() else {
            return;
        };
        let hotkeys = Hotkeys::load(&mut self.session.settings);
        self.split_menu = Some(OpenMenu {
            split,
            entries: self.session.split_menu_entries(&found, &hotkeys),
            at,
            submenu: None,
        });
        cx.notify();
    }

    /// Runs a menu entry (or `SplitHeader`'s middle click) for a split.
    pub(super) fn split_menu_action(
        &mut self,
        split: SplitId,
        action: MenuAction,
        cx: &mut Context<Self>,
    ) {
        self.split_menu = None;
        let Some(found) = self.split_by_id(split).cloned() else {
            return;
        };
        if let Some(command) = self.session.split_menu_action(&found, action) {
            self.split_command(&found, command, cx);
        }
        cx.notify();
    }

    /// A split hotkey (`Split::addShortcuts`) for `split`.
    pub(super) fn split_hotkey(
        &mut self,
        split: SplitId,
        name: &str,
        args: &[String],
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.split_by_id(split).cloned() else {
            return;
        };
        if let Some(command) = self.session.split_hotkey(&found, name, args) {
            self.split_command(&found, command, cx);
        }
        cx.notify();
    }

    /// What the session hands back for the window to do.
    fn split_command(&mut self, split: &Split, command: SplitCommand, cx: &mut Context<Self>) {
        let id = split.id;
        match command {
            SplitCommand::ChangeChannel => self.open_prompt(PromptKind::ChangeChannel(id), cx),
            SplitCommand::Close => self.close_split(id, cx),
            SplitCommand::SetContext(index) => {
                let changed = self
                    .split_mut(id)
                    .and_then(|split| split.multi.as_mut())
                    .filter(|multi| index < multi.children.len())
                    .map(|multi| multi.active = index)
                    .is_some();
                if changed {
                    self.session.save_layout();
                    self.splits.remove(&id);
                    self.sync_views(cx);
                }
            }
            SplitCommand::SetModerationMode(on) => {
                if let Some(split) = self.split_mut(id) {
                    split.moderation_mode = on;
                }
                self.session.save_layout();
            }
            // The line runs in the split's own channel.
            SplitCommand::Run { line, .. } => {
                self.send(id, &line, cx);
            }
            // `ChannelView::clearMessages`: what is shown so far goes away.
            SplitCommand::ClearMessages => {
                let next = split_channel_name(split)
                    .and_then(|name| self.session.state.channel(&name))
                    .and_then(|channel| channel.messages.iter().map(|m| m.seq + 1).max());
                if let (Some(next), Some(view)) = (next, self.splits.get_mut(&id)) {
                    view.index.hide_before(next);
                    // The list starts over from what is left.
                    view.seen = None;
                    self.sync_views(cx);
                }
            }
            SplitCommand::ExplainMoving | SplitCommand::ExplainSplitting => {
                self.split_notice(
                    id,
                    "Moving and adding splits by dragging needs egui for now.",
                );
            }
            SplitCommand::Popup
            | SplitCommand::PopupOverlay
            | SplitCommand::ToggleOverlayInertia(_)
            | SplitCommand::Search
            | SplitCommand::SetFilters
            | SplitCommand::FollowedChannels
            | SplitCommand::ChatterList => {
                self.split_notice(id, "This isn't in the GPUI renderer yet: switch to egui.");
            }
        }
    }

    /// A system message in the split's channel.
    pub(super) fn split_notice(&mut self, split: SplitId, text: &str) {
        let name = self.split_by_id(split).and_then(split_channel_name);
        if let Some(channel) = name.and_then(|name| self.session.state.channel_mut(&name)) {
            channel.push(Message::system(text));
        }
    }

    pub(super) fn split_by_id(&self, id: SplitId) -> Option<&Split> {
        self.session
            .layout
            .windows
            .iter()
            .flat_map(|window| &window.tabs)
            .flat_map(|tab| tab.splits.splits())
            .find(|split| split.id == id)
    }

    pub(super) fn split_mut(&mut self, id: SplitId) -> Option<&mut Split> {
        self.session
            .layout
            .windows
            .iter_mut()
            .flat_map(|window| &mut window.tabs)
            .find_map(|tab| tab.splits.split_mut(id))
    }

    /// The open menu, over everything else; a click outside closes it.
    pub(super) fn split_menu_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.split_menu.as_ref()?;
        let header = &self.theme.splits.header;
        let hover = theme_color(self.theme.tabs.regular.backgrounds.hover);
        let mut panel = div()
            .id("split-menu")
            .w(px(MENU_WIDTH))
            .flex()
            .flex_col()
            .py(px(4.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(theme_color(header.border))
            .bg(theme_color(header.background))
            .text_size(px(12.0))
            .text_color(theme_color(header.text))
            .shadow_md()
            .occlude();
        let split = menu.split;
        for (row, entry) in menu.entries.iter().enumerate() {
            panel = match entry {
                MenuEntry::Separator => panel.child(separator(header.border)),
                MenuEntry::Submenu { label, entries } => {
                    let open = menu.submenu == Some(row);
                    let mut rows = vec![
                        menu_row(
                            ("submenu", row),
                            label,
                            if open { "▾" } else { "▸" },
                            None,
                            hover,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(menu) = &mut this.split_menu {
                                menu.submenu = (menu.submenu != Some(row)).then_some(row);
                            }
                            cx.notify();
                        })),
                    ];
                    if open {
                        for (i, entry) in entries.iter().enumerate() {
                            if let MenuEntry::Item {
                                label,
                                shortcut,
                                action,
                                checked,
                            } = entry
                            {
                                let action = *action;
                                rows.push(
                                    menu_row(
                                        ("sub-item", row * 100 + i),
                                        label,
                                        shortcut,
                                        *checked,
                                        hover,
                                    )
                                    .pl(px(22.0))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.split_menu_action(split, action, cx);
                                        },
                                    )),
                                );
                            }
                        }
                    }
                    panel.children(rows)
                }
                MenuEntry::Item {
                    label,
                    shortcut,
                    action,
                    checked,
                } => {
                    let action = *action;
                    panel.child(
                        menu_row(("item", row), label, shortcut, *checked, hover).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.split_menu_action(split, action, cx);
                            }),
                        ),
                    )
                }
            };
        }
        let backdrop = div()
            .id("split-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.split_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.split_menu = None;
                    cx.notify();
                }),
            )
            .child(anchored().position(menu.at).snap_to_window().child(panel));
        Some(deferred(backdrop).with_priority(1))
    }
}

fn separator(color: chatterino_core::theme::Rgba) -> Div {
    div().my(px(3.0)).h(px(1.0)).w_full().bg(theme_color(color))
}

/// One row: a check mark for checkable entries, the label and the
/// hotkey on the right.
fn menu_row(
    id: impl Into<gpui::ElementId>,
    label: &str,
    right: &str,
    checked: Option<bool>,
    hover: gpui::Rgba,
) -> gpui::Stateful<Div> {
    let check = match checked {
        Some(true) => "✓",
        _ => "",
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .px(px(8.0))
        .py(px(3.0))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(div().w(px(14.0)).flex_none().child(check))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .child(SharedString::from(label.to_owned())),
        )
        .child(
            div()
                .flex_none()
                .pl(px(10.0))
                .opacity(0.7)
                .child(SharedString::from(right.to_owned())),
        )
}
