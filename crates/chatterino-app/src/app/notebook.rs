//! The tab bar (`Notebook`, `SplitNotebook`, `NotebookTab`): drawing the
//! tabs, their right-click menu, renaming, closing with confirmation,
//! dragging to reorder, and the tab hotkeys. The rules live in
//! `chatterino_core::notebook`.

use chatterino_core::layout::{SplitTree, Tab};
use chatterino_core::notebook::{self as nb, CloseScope, LiveStatus};
use chatterino_core::tab_highlight::HighlightState;
use chatterino_settings::enums::TabStyle;
use chatterino_settings::hotkeys::Category;
use chatterino_settings::keys;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, pos2, vec2};

use super::{ChatterinoApp, rgba, split_channel_names};
use crate::settings_dialog::Preference;

/// `NOTEBOOK_TAB_HEIGHT`.
const TAB_HEIGHT: f32 = 28.0;

/// Wheel movement, in points, that switches one tab (a trackpad's small
/// deltas add up to it, like Qt's 120 per notch).
const WHEEL_STEP: f32 = 40.0;

/// The tab bar's state between frames.
#[derive(Default)]
pub struct NotebookUi {
    rename: Option<Rename>,
    confirm: Option<Confirm>,
    /// The tab being dragged to a new place, and its width.
    dragging: Option<(u64, f32)>,
    /// The tab whose X the last press was on (`mouseDownX_`).
    pressed_x: Option<u64>,
    /// Wheel movement not yet turned into a tab switch (`mouseWheelDelta_`).
    wheel_delta: f32,
    /// The tab bar's area last frame, for its own right-click menu.
    bar: Option<Rect>,
}

/// The "Rename Tab" dialog (`NotebookTab::showRenameDialog`).
struct Rename {
    tab: u64,
    text: String,
    placeholder: String,
    focus: bool,
}

/// A `QMessageBox::question` before tabs are closed.
struct Confirm {
    title: String,
    text: String,
    close: Close,
}

enum Close {
    One(u64),
    Many(u64, CloseScope),
}

/// What a tab bar interaction asked for, run once drawing is done.
enum Event {
    Select(usize),
    Rename(u64),
    Close(u64),
    /// "Close Tab" in the menu closes without asking.
    CloseNow(u64),
    CloseMany(u64, CloseScope),
    Duplicate(u64),
    Highlights(u64, bool),
    AlwaysShow(u64, bool),
    Lock(bool),
    TopMost(bool),
    Sort,
    Move(u64, usize),
    Add,
    Settings,
}

/// What a tab shows, gathered before drawing.
struct TabInfo {
    uid: u64,
    title: String,
    selected: bool,
    highlight: HighlightState,
    live: LiveStatus,
    highlights_enabled: bool,
    always_show: bool,
}

/// What the tab and notebook menus show.
struct MenuInfo {
    close_shortcut: String,
    locked: bool,
    top_most: bool,
}

impl ChatterinoApp {
    /// `Notebook::getVisibleTabCount` and friends: which tabs are shown.
    /// Every tab is, until tab visibility lands.
    fn visible_tabs(&self) -> Vec<bool> {
        vec![true; self.main_window().tabs.len()]
    }

    fn tab_infos(&self) -> Vec<TabInfo> {
        self.main_window()
            .tabs
            .iter()
            .map(|tab| {
                let names = tab
                    .splits
                    .splits()
                    .into_iter()
                    .flat_map(split_channel_names);
                let live = LiveStatus::of(names.filter_map(|name| {
                    self.state
                        .channel(&name)
                        .map(|c| (c.live.status.live, c.live.status.rerun))
                }));
                TabInfo {
                    uid: tab.uid.0,
                    title: tab.title(),
                    selected: tab.selected,
                    highlight: self.tab_highlights.state(tab.uid.0),
                    live,
                    highlights_enabled: tab.highlights_enabled,
                    always_show: tab.always_show,
                }
            })
            .collect()
    }

    /// The tab bar above the splits, with the settings and account
    /// buttons on its right.
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let tabs = self.tab_infos();
        let visible = self.visible_tabs();
        let menu = MenuInfo {
            close_shortcut: self
                .hotkeys
                .display_sequence(Category::Window, "removeTab", None)
                .to_string(),
            locked: self.settings.get(&keys::LOCK_NOTEBOOK_LAYOUT),
            top_most: self.settings.get(&keys::WINDOW_TOP_MOST),
        };
        let style = TabStyleInfo {
            show_x: self.settings.get(&keys::SHOW_TAB_CLOSE_BUTTON),
            show_live: self.settings.get(&keys::SHOW_TAB_LIVE),
            compact: self.settings.get(&keys::TAB_STYLE) == TabStyle::Compact,
            focused: ui.input(|i| i.viewport().focused.unwrap_or(true)),
            font: egui::TextStyle::Body.resolve(ui.style()),
        };
        let rename_on_click = !self.settings.get(&keys::DISABLE_TAB_RENAMING_ON_CLICK);
        let dragging_split = self.split_drag.is_some();
        let mut events = Vec::new();

        // The notebook's own menu, for a right click between the tabs
        // (`Notebook::mousePressEvent`). Registered first so the tabs
        // on top of it win.
        if let Some(bar) = self.notebook.bar {
            let response = ui.interact(bar, ui.scope_id().with("notebook-bg"), Sense::click());
            response.context_menu(|ui| notebook_menu_ui(ui, &menu, &mut events));
            // `Notebook::wheelEvent`: the wheel over the tabs switches tabs.
            if response.contains_pointer() {
                self.notebook.wheel_delta += ui.input(|i| {
                    i.events
                        .iter()
                        .map(|e| match e {
                            // A mouse wheel notch is a whole step.
                            egui::Event::MouseWheel { unit, delta, .. } => match unit {
                                egui::MouseWheelUnit::Point => delta.y,
                                _ => delta.y * WHEEL_STEP,
                            },
                            _ => 0.0,
                        })
                        .sum::<f32>()
                });
            }
        }

        let bar = ui
            .horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // The notebook's preferences button
                    // (`/appearance/hidePreferencesButton`).
                    if !self.settings.get(&keys::HIDE_PREFERENCES_BUTTON)
                        && ui
                            .add(
                                egui::Button::image(egui::include_image!(
                                    "../../../../resources/buttons/settings-darkMode.svg"
                                ))
                                .frame(false),
                            )
                            .on_hover_text("Settings")
                            .clicked()
                    {
                        events.push(Event::Settings);
                    }
                    if !self.settings.get(&keys::HIDE_USER_BUTTON) {
                        self.account_button(ui);
                    }
                    ui.with_layout(
                        egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
                        |ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            for (i, tab) in tabs.iter().enumerate() {
                                let response = self.tab_ui(ui, tab, &style, &mut events);
                                // NotebookTab::dragEnterEvent: dragging a
                                // split over a tab opens it.
                                // mousePressEvent: a press selects the tab.
                                let pressed =
                                    response.hovered() && ui.input(|i| i.pointer.primary_pressed());
                                if pressed || (dragging_split && response.contains_pointer()) {
                                    events.push(Event::Select(i));
                                }
                                if response.double_clicked() && rename_on_click {
                                    events.push(Event::Rename(tab.uid));
                                }
                                if response.middle_clicked() {
                                    events.push(Event::Close(tab.uid));
                                }
                                // NotebookTab::mouseMoveEvent: a dragged tab
                                // takes the place of the tab under the mouse.
                                // Only the dragged tab's width of the target
                                // counts (`Notebook::tabAt`), so a narrow tab
                                // over a wide one doesn't swap back and forth.
                                if let Some((dragged, width)) = self.notebook.dragging
                                    && dragged != tab.uid
                                    && !menu.locked
                                    && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| {
                                        egui::Rect::from_min_size(
                                            response.rect.min,
                                            vec2(
                                                response.rect.width().min(width),
                                                response.rect.height(),
                                            ),
                                        )
                                        .contains(p)
                                    })
                                {
                                    events.push(Event::Move(dragged, i));
                                }
                                response.context_menu(|ui| {
                                    tab_menu_ui(ui, tab, i, &visible, &menu, &mut events);
                                });
                            }
                            if add_button(ui, &self.theme.tabs).clicked() {
                                events.push(Event::Add);
                            }
                        },
                    );
                });
            })
            .response
            .rect;
        self.notebook.bar = Some(bar);
        // Notebook::paintEvent: the line under the tabs.
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(bar.left(), bar.bottom()), vec2(bar.width(), 2.0)),
            0.0,
            rgba(self.theme.tabs.divider_line),
        );
        if !ui.input(|i| i.pointer.primary_down()) {
            self.notebook.dragging = None;
            self.notebook.pressed_x = None;
        }

        // Notebook::scrollTabs: one tab per wheel notch.
        if self.notebook.wheel_delta.abs() >= WHEEL_STEP {
            let up = self.notebook.wheel_delta > 0.0;
            self.notebook.wheel_delta = 0.0;
            self.open_tab_by(if up { "previous" } else { "next" });
        }

        for event in events {
            self.tab_event(event);
        }
    }

    /// One `NotebookTab`, drawn like `NotebookTab::paintEvent`.
    fn tab_ui(
        &mut self,
        ui: &mut egui::Ui,
        tab: &TabInfo,
        style: &TabStyleInfo,
        events: &mut Vec<Event>,
    ) -> egui::Response {
        let theme = &self.theme.tabs;
        let colors = if tab.selected {
            theme.selected
        } else {
            match tab.highlight {
                HighlightState::Highlighted => theme.highlighted,
                HighlightState::NewMessage => theme.new_message,
                HighlightState::None => theme.regular,
            }
        };
        let text_color = rgba(colors.text);
        let divider = if style.compact { 1.5 } else { 1.0 };
        let galley = ui
            .painter()
            .layout_no_wrap(tab.title.clone(), style.font.clone(), text_color);
        // normalTabWidthForHeight.
        let extra = if style.show_x { 32.0 } else { 16.0 } / divider;
        let width = (galley.size().x + extra).clamp(TAB_HEIGHT, 150.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, TAB_HEIGHT), Sense::click_and_drag());
        let hovered = response.contains_pointer();

        // getXRect.
        let x_size: f32 = 16.0;
        let reducer = if style.compact { 4.0 } else { 0.0 };
        let x_rect = Rect::from_min_size(
            pos2(
                rect.right() - (20.0 - reducer),
                rect.center().y - (x_size / 3.0).floor() - if tab.selected { 1.0 } else { 0.0 },
            ),
            vec2(x_size, x_size),
        );
        let draw_x = style.show_x && (hovered || tab.selected);
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let over_x = draw_x && pointer.is_some_and(|p| x_rect.contains(p));

        // mousePressEvent: a press selects the tab and starts a drag.
        if response.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
            self.notebook.pressed_x = over_x.then_some(tab.uid);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.notebook.dragging = Some((tab.uid, rect.width()));
        }
        // mouseReleaseEvent: pressing and releasing on the X asks to close
        // the tab.
        if ui.input(|i| i.pointer.primary_released())
            && self.notebook.pressed_x == Some(tab.uid)
            && over_x
        {
            events.push(Event::Close(tab.uid));
        }

        let painter = ui.painter_at(rect);
        let bg_rect = if tab.selected {
            rect
        } else {
            rect.with_min_y(rect.top() + 1.0)
        };
        painter.rect_filled(
            bg_rect,
            0.0,
            rgba(if style.focused {
                colors.backgrounds.regular
            } else {
                colors.backgrounds.unfocused
            }),
        );
        let line = if hovered {
            colors.line.hover
        } else if style.focused {
            colors.line.regular
        } else {
            colors.line.unfocused
        };
        let thickness = if tab.selected { 2.0 } else { 1.0 };
        painter.rect_filled(
            Rect::from_min_size(bg_rect.min, vec2(bg_rect.width(), thickness)),
            0.0,
            rgba(line),
        );

        // The live indicator: live wins over rerun.
        if style.show_live && (tab.live.live || tab.live.rerun) {
            let color = if tab.live.live {
                theme.live_indicator
            } else {
                theme.rerun_indicator
            };
            let shift = if tab.selected { 0.0 } else { 1.0 };
            painter.circle_filled(
                pos2(rect.right() - 7.0 + 2.0, rect.top() + 4.0 + 2.0 + shift),
                2.0,
                rgba(color),
            );
        }

        // The title: centered, or left-aligned and cut when too long.
        let offset = (4.0 / divider).floor();
        let mut text_rect = Rect::from_min_max(
            pos2(rect.left() + offset, rect.top()),
            pos2(rect.right() - offset, rect.bottom()),
        )
        .translate(vec2(0.0, if tab.selected { 1.0 } else { 2.0 }));
        if draw_x {
            text_rect.max.x -= TAB_HEIGHT / 2.0;
        }
        let x = if galley.size().x > text_rect.width() {
            text_rect.left()
        } else {
            text_rect.center().x - galley.size().x / 2.0
        };
        let y = text_rect.center().y - galley.size().y / 2.0;
        painter
            .with_clip_rect(text_rect.intersect(rect))
            .galley(pos2(x, y), galley, text_color);

        if draw_x {
            if over_x {
                let shade = Color32::from_black_alpha(64);
                painter.rect_filled(x_rect, 0.0, shade);
                if self.notebook.pressed_x == Some(tab.uid)
                    && ui.input(|i| i.pointer.primary_down())
                {
                    painter.rect_filled(x_rect, 0.0, shade);
                }
            }
            let a = 4.0;
            let stroke = Stroke::new(1.0, text_color);
            painter.line_segment(
                [
                    x_rect.left_top() + vec2(a, a),
                    x_rect.right_bottom() - vec2(a, a),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    x_rect.right_top() + vec2(-a, a),
                    x_rect.left_bottom() + vec2(a, -a),
                ],
                stroke,
            );
        }
        response
    }

    fn tab_event(&mut self, event: Event) {
        match event {
            Event::Select(i) => self.select_tab(i),
            Event::Rename(uid) => {
                if let Some(tab) = self.tab_by_uid(uid) {
                    self.notebook.rename = Some(Rename {
                        tab: uid,
                        text: tab.custom_title.clone().unwrap_or_default(),
                        placeholder: tab.splits.title(),
                        focus: true,
                    });
                }
            }
            Event::Close(uid) => {
                self.notebook.confirm = Some(Confirm {
                    title: "Remove this tab".to_owned(),
                    text: "Are you sure that you want to remove this tab?".to_owned(),
                    close: Close::One(uid),
                });
            }
            Event::CloseNow(uid) => {
                if let Some(i) = self.tab_index_of(uid) {
                    self.close_tab(i);
                }
            }
            Event::CloseMany(uid, scope) => {
                let (title, text) = scope.texts(false);
                self.notebook.confirm = Some(Confirm {
                    title,
                    text,
                    close: Close::Many(uid, scope),
                });
            }
            Event::Duplicate(uid) => self.duplicate_tab(uid),
            Event::Highlights(uid, on) => {
                if let Some(tab) = self.tab_by_uid_mut(uid) {
                    tab.highlights_enabled = on;
                }
            }
            Event::AlwaysShow(uid, on) => {
                if let Some(tab) = self.tab_by_uid_mut(uid) {
                    tab.always_show = on;
                }
            }
            Event::Lock(on) => self.settings.set(&keys::LOCK_NOTEBOOK_LAYOUT, on),
            Event::TopMost(on) => self.settings.set(&keys::WINDOW_TOP_MOST, on),
            Event::Sort => {
                // The menu entry is disabled while the layout is locked.
                if !self.settings.get(&keys::LOCK_NOTEBOOK_LAYOUT) {
                    nb::sort_alphabetically(&mut self.layout.main_window_mut().tabs);
                }
            }
            Event::Move(uid, to) => {
                if let Some(from) = self.tab_index_of(uid) {
                    self.rearrange_tab(from, to);
                }
            }
            Event::Add => self.new_tab(),
            Event::Settings => self.open_settings(Preference::None),
        }
    }

    fn tab_by_uid(&self, uid: u64) -> Option<&Tab> {
        self.main_window().tabs.iter().find(|t| t.uid.0 == uid)
    }

    fn tab_by_uid_mut(&mut self, uid: u64) -> Option<&mut Tab> {
        self.layout
            .main_window_mut()
            .tabs
            .iter_mut()
            .find(|t| t.uid.0 == uid)
    }

    /// `Notebook::rearrangePage`: does nothing while the layout is locked.
    fn rearrange_tab(&mut self, from: usize, to: usize) {
        if self.settings.get(&keys::LOCK_NOTEBOOK_LAYOUT) {
            return;
        }
        nb::move_item(&mut self.layout.main_window_mut().tabs, from, to);
    }

    /// `Notebook::duplicatePage`: a copy right after the tab, not
    /// selected, with the same highlight state.
    fn duplicate_tab(&mut self, uid: u64) {
        let Some(index) = self.tab_index_of(uid) else {
            return;
        };
        let original = self.main_window().tabs[index].clone();
        let copy = nb::duplicate(&original, &mut self.ids);
        let new_uid = copy.uid.0;
        self.layout.main_window_mut().tabs.insert(index + 1, copy);
        self.tab_highlights.copy_tab(uid, new_uid);
        self.sync_channels();
    }

    /// `Notebook::removePage`: picks the tab to select first, like a web
    /// browser (the next visible tab, else the previous one).
    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.main_window().tabs.len() {
            return;
        }
        let visible = self.visible_tabs();
        let was_selected = self.main_window().tabs[index].selected;
        let next = nb::selection_after_remove(&visible, index);
        let window = self.layout.main_window_mut();
        let uid = window.tabs[index].uid.0;
        window.tabs.remove(index);
        self.tab_history.remove_page(uid);
        // The Rust layout always keeps one tab.
        if window.tabs.is_empty() {
            window.tabs.push(Tab::new(SplitTree::default()));
        }
        if was_selected {
            let next = next.unwrap_or(0);
            for (i, tab) in window.tabs.iter_mut().enumerate() {
                tab.selected = i == next;
            }
            self.focused = window.tabs[next].splits.splits().first().map(|s| s.id);
        }
        self.sync_channels();
    }

    /// "Close Multiple Tabs".
    fn close_tabs(&mut self, uid: u64, scope: CloseScope) {
        let Some(index) = self.tab_index_of(uid) else {
            return;
        };
        let visible = self.visible_tabs();
        // Highest index first, so the others keep their places.
        for i in nb::tabs_to_close(&visible, index, scope) {
            self.close_tab(i);
        }
    }

    /// The `moveTab` hotkey.
    pub(super) fn move_selected_tab(&mut self, arg: Option<&str>) {
        let Some(arg) = arg else {
            tracing::warn!(
                "moveTab shortcut called without arguments. Takes only one argument: new index (number, \"next\" or \"previous\")"
            );
            return;
        };
        let selected = self.selected_tab_index();
        match nb::move_target(selected, self.main_window().tabs.len(), arg) {
            Ok(Some(to)) => self.rearrange_tab(selected, to),
            Ok(None) => {}
            Err(err) => tracing::warn!("{err}"),
        }
    }

    /// The `removeTab` hotkey: closes the selected tab without asking.
    pub(super) fn remove_selected_tab(&mut self) {
        self.close_tab(self.selected_tab_index());
    }

    /// The rename or close dialog is open: like Qt's modal dialogs, it
    /// keeps hotkeys from the window.
    pub(super) fn notebook_modal_open(&self) -> bool {
        self.notebook.rename.is_some() || self.notebook.confirm.is_some()
    }

    /// The rename and close-confirmation dialogs.
    pub(super) fn notebook_dialogs_ui(&mut self, ctx: &egui::Context) {
        if let Some(rename) = &mut self.notebook.rename {
            let mut done = None;
            let modal = egui::Modal::new(egui::Id::unique("rename-tab")).show(ctx, |ui| {
                ui.set_min_width(250.0);
                ui.heading("Rename Tab");
                ui.label("Name:");
                let edit = egui::TextEdit::singleline(&mut rename.text)
                    .hint_text(rename.placeholder.as_str())
                    .desired_width(250.0);
                let mut output = edit.show(ui);
                if rename.focus {
                    rename.focus = false;
                    output.response.request_focus();
                    // `selectAll`.
                    let all = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(rename.text.chars().count()),
                    );
                    output.state.cursor.set_char_range(Some(all));
                    output.state.store(ui.ctx(), output.response.id);
                }
                let enter =
                    output.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || enter {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
            if modal.should_close() && done.is_none() {
                done = Some(false);
            }
            if let Some(accepted) = done {
                let rename = self.notebook.rename.take().expect("open above");
                if accepted && let Some(tab) = self.tab_by_uid_mut(rename.tab) {
                    tab.custom_title = nb::renamed_title(&rename.text);
                }
            }
        }

        if let Some(confirm) = &self.notebook.confirm {
            let mut done = None;
            let modal = egui::Modal::new(egui::Id::unique("close-tabs")).show(ctx, |ui| {
                ui.heading(confirm.title.as_str());
                ui.label(confirm.text.as_str());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    // Yes is the default button.
                    if ui.button("Yes").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
            if modal.should_close() && done.is_none() {
                done = Some(false);
            }
            if let Some(yes) = done {
                let confirm = self.notebook.confirm.take().expect("open above");
                if yes {
                    match confirm.close {
                        Close::One(uid) => {
                            if let Some(i) = self.tab_index_of(uid) {
                                self.close_tab(i);
                            }
                        }
                        Close::Many(uid, scope) => self.close_tabs(uid, scope),
                    }
                }
            }
        }
    }
}

struct TabStyleInfo {
    show_x: bool,
    show_live: bool,
    compact: bool,
    focused: bool,
    font: egui::FontId,
}

/// The tab's right-click menu (`NotebookTab::NotebookTab`).
fn tab_menu_ui(
    ui: &mut egui::Ui,
    tab: &TabInfo,
    index: usize,
    visible: &[bool],
    menu: &MenuInfo,
    events: &mut Vec<Event>,
) {
    if ui.button("Rename Tab…").clicked() {
        events.push(Event::Rename(tab.uid));
        ui.close();
    }
    if ui
        .add(egui::Button::new("Close Tab").shortcut_text(menu.close_shortcut.as_str()))
        .clicked()
    {
        events.push(Event::CloseNow(tab.uid));
        ui.close();
    }
    let many = visible.iter().filter(|v| **v).count() > 1;
    ui.add_enabled_ui(many, |ui| {
        ui.menu_button("Close Multiple Tabs", |ui| {
            for scope in [
                CloseScope::AllVisible,
                CloseScope::Before,
                CloseScope::After,
                CloseScope::Others,
            ] {
                let (label, _) = scope.texts(false);
                let enabled = nb::close_scope_enabled(visible, index, scope);
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    events.push(Event::CloseMany(tab.uid, scope));
                    ui.close();
                }
            }
        });
    });
    if ui.button("Duplicate Tab").clicked() {
        events.push(Event::Duplicate(tab.uid));
        ui.close();
    }
    let mut highlights = tab.highlights_enabled;
    if ui
        .checkbox(&mut highlights, "Mark Tab as Unread on New Messages")
        .clicked()
    {
        events.push(Event::Highlights(tab.uid, highlights));
        ui.close();
    }
    let mut always_show = tab.always_show;
    if ui
        .checkbox(&mut always_show, "Show tab while offline")
        .on_hover_text("Show the tab while offline even if \"Only show live tabs\" is selected")
        .clicked()
    {
        events.push(Event::AlwaysShow(tab.uid, always_show));
        ui.close();
    }
    ui.separator();
    notebook_menu_ui(ui, menu, events);
}

/// `SplitNotebook::addNotebookActionsToMenu`.
fn notebook_menu_ui(ui: &mut egui::Ui, menu: &MenuInfo, events: &mut Vec<Event>) {
    let mut locked = menu.locked;
    if ui.checkbox(&mut locked, "Lock Tab Layout").clicked() {
        events.push(Event::Lock(locked));
        ui.close();
    }
    let mut top_most = menu.top_most;
    if ui.checkbox(&mut top_most, "Top most window").clicked() {
        events.push(Event::TopMost(top_most));
        ui.close();
    }
    if ui
        .add_enabled(!menu.locked, egui::Button::new("Sort Tabs Alphabetically"))
        .clicked()
    {
        events.push(Event::Sort);
        ui.close();
    }
}

/// The notebook's "+" button (`NotebookButton::Plus`).
fn add_button(ui: &mut egui::Ui, tabs: &chatterino_core::theme::Tabs) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(TAB_HEIGHT, TAB_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    let color = rgba(tabs.regular.text);
    if response.hovered() {
        painter.rect_filled(rect, 0.0, color.gamma_multiply(0.15));
    }
    let c = rect.center();
    let a = 6.0;
    let stroke = Stroke::new(1.0, color);
    painter.line_segment([pos2(c.x - a, c.y), pos2(c.x + a, c.y)], stroke);
    painter.line_segment([pos2(c.x, c.y - a), pos2(c.x, c.y + a)], stroke);
    response.on_hover_text("Add new tab")
}
