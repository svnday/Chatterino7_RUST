//! The Commands and Filters pages, and the filter creator.
//!
//! Ported from `widgets/settingspages/CommandPage.cpp`,
//! `widgets/settingspages/FiltersPage.cpp` and
//! `widgets/dialogs/ChannelFilterEditorDialog.cpp`, like the egui pages;
//! their models are in `chatterino_session::settings_pages`.

use chatterino_core::commands::Command;
use chatterino_core::filters::{FilterRecord, IDENTIFIERS};
use chatterino_session::settings_pages::commands::{
    self, DUPLICATES_WARNING, HELP_TEXT, HELP_URL, duplicates, import_error, parse_c1_commands,
};
use chatterino_session::settings_pages::filters::{
    self, BINARY_OPS, EditorDialog, FILTERS_DOCUMENTATION, VALUE_TYPES, VARIABLE_HELP,
    ValueSpecifier,
};
use chatterino_settings::keys;
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, PromptLevel, SharedString, Subscription, Window,
    anchored, deferred, div, prelude::*, px, rgba,
};

use super::SettingsWindow;
use super::table::{TableId, TableOptions};
use super::widgets::{color, *};
use crate::input::{Cancelled, ChatInput, InputColors, InputEvent, Submit};

/// `EditableModelView::addRegexHelpLink`-style link.
fn link(id: &'static str, text: &'static str, url: &'static str) -> impl IntoElement {
    div()
        .id(id)
        .text_color(color(0x9999ff))
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(move |_, _, cx| cx.open_url(url))
        .child(text)
}

/// Which list of the filter creator is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    Type(Side),
    Variable(Side),
    Op,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

/// `ChannelFilterEditorDialog`, over the settings.
pub(super) struct FilterCreator {
    dialog: EditorDialog,
    title: Entity<ChatInput>,
    left: Entity<ChatInput>,
    right: Entity<ChatInput>,
    menu: Option<Menu>,
    /// Which list a click outside last closed, and when.
    menu_closed: Option<(Menu, std::time::Instant)>,
    _events: Vec<Subscription>,
}

impl FilterCreator {
    fn spec(&mut self, side: Side) -> &mut ValueSpecifier {
        match side {
            Side::Left => &mut self.dialog.left,
            Side::Right => &mut self.dialog.right,
        }
    }

    fn input(&self, side: Side) -> &Entity<ChatInput> {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }
}

impl SettingsWindow {
    /// The Commands page edits the main window's commands live
    /// (`CommandController::items`); Ok writes `commands.json`.
    pub(super) fn set_commands(&mut self, edited: Vec<Command>, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat.upgrade() {
            chat.update(cx, |chat, cx| {
                chat.commands.set_custom_commands(edited);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// `CommandPage`.
    pub(super) fn commands_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let extra = if self.c1_commands.is_some() {
            vec![
                button("import-c1", "Import commands from Chatterino 1", true)
                    .on_click(cx.listener(|this, _, window, cx| this.import_c1(window, cx)))
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };
        let table = self.table(
            TableId::Commands,
            TableOptions::new(&commands::COLUMNS, &commands::SEARCHED),
            extra,
            cx,
        );
        let has_duplicates = self.chat.upgrade().is_some_and(|chat| {
            duplicates(chat.read(cx).commands.custom_commands()).contains(&true)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().flex_1().min_h_0().child(table))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .child(
                        div()
                            .text_color(color(0xbbbbbb))
                            .child(HELP_TEXT.replace(' ', "\u{a0}")),
                    )
                    .child(link("commands-help", "more info", HELP_URL)),
            )
            .when(has_duplicates, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_color(color(0xffff00))
                        .child(DUPLICATES_WARNING),
                )
            })
            .into_any_element()
    }

    /// "Import commands from Chatterino 1".
    fn import_c1(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.c1_commands.clone() else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let Some(chat) = self.chat.upgrade() else {
                    return;
                };
                let mut all = chat.read(cx).commands.custom_commands().to_vec();
                all.extend(parse_c1_commands(&text));
                self.set_commands(all, cx);
            }
            Err(err) => {
                drop(window.prompt(
                    PromptLevel::Warning,
                    "Chatterino 1 Importer",
                    Some(&import_error(&err)),
                    &["OK"],
                    cx,
                ));
            }
        }
    }

    /// `FiltersPage`.
    pub(super) fn filters_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut options = TableOptions::new(&filters::COLUMNS, &filters::SEARCHED);
        options.on_add = Some(|this, window, cx| this.open_filter_creator(window, cx));
        // `tableCellClicked` on the Valid column.
        options.on_cell_click = Some(|this, row, column, window, cx| {
            if column != 2 {
                return;
            }
            let Some(record) = this
                .settings(cx)
                .and_then(|s| filters::load(s).into_iter().nth(row))
            else {
                return;
            };
            let (_, text, details) = filters::validity_message(&record.filter_text);
            drop(window.prompt(PromptLevel::Info, &text, Some(&details), &["OK"], cx));
        });
        let extra = vec![
            button("filters-quick-add", "Quick Add", true)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| {
                        let mut rows = filters::load(s);
                        rows.push(filters::quick_add_record());
                        filters::store(s, &rows);
                    });
                }))
                .into_any_element(),
            link("filters-help", "filter info", FILTERS_DOCUMENTATION).into_any_element(),
        ];
        let table = self.table(TableId::Filters, options, extra, cx);
        let exclude = self
            .settings(cx)
            .is_some_and(|s| s.get(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().flex_none().child(filters::NOTE))
            .child(div().flex_1().min_h_0().child(table))
            .child(
                div().flex_none().child(
                    checkbox(
                        "filters-exclude",
                        "Do not filter my own messages",
                        exclude,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            s.set(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER, !exclude);
                        });
                    })),
                ),
            )
            .into_any_element()
    }

    fn open_filter_creator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_creator.is_some() {
            return;
        }
        let dialog = EditorDialog::default();
        let colors = InputColors {
            text: color(TEXT),
            selection: rgba(0x4fc3f766),
            cursor: color(TEXT),
        };
        let field = |text: &str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = ChatInput::new(colors, cx);
                input.set_text(text);
                input
            })
        };
        let title = field(&dialog.title, cx);
        let left = field(&dialog.left.value, cx);
        let right = field(&dialog.right.value, cx);
        let mut events = Vec::new();
        for input in [&title, &left, &right] {
            // Enter keeps the text (the input clears itself).
            events.push(cx.subscribe(input, |_, input, Submit(text), cx| {
                input.update(cx, |input, cx| {
                    input.set_text_and_cursor(text, usize::MAX, cx)
                });
            }));
            // The input takes Escape: close the open list, else the creator.
            events.push(cx.subscribe(input, |this, _, _: &Cancelled, cx| {
                this.close_filter_creator_layer(cx);
            }));
        }
        for side in [Side::Left, Side::Right] {
            let input = if side == Side::Left { &left } else { &right };
            // `QIntValidator(0, INT_MAX)` for numbers.
            events.push(
                cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
                    if *event != InputEvent::Edited {
                        return;
                    }
                    let Some(creator) = &mut this.filter_creator else {
                        return;
                    };
                    let text = input.read(cx).text().to_owned();
                    if creator.spec(side).kind == 1 && text.contains(|c: char| !c.is_ascii_digit())
                    {
                        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                        input.update(cx, |input, cx| {
                            input.set_text_and_cursor(&digits, usize::MAX, cx)
                        });
                    }
                }),
            );
        }
        window.focus(&title.focus_handle(cx), cx);
        self.filter_creator = Some(FilterCreator {
            dialog,
            title,
            left,
            right,
            menu: None,
            menu_closed: None,
            _events: events,
        });
        cx.notify();
    }

    /// Ok: adds the built filter.
    fn finish_filter_creator(&mut self, cx: &mut Context<Self>) {
        let Some(mut creator) = self.filter_creator.take() else {
            return;
        };
        creator.dialog.title = creator.title.read(cx).text().to_owned();
        creator.dialog.left.value = creator.left.read(cx).text().to_owned();
        creator.dialog.right.value = creator.right.read(cx).text().to_owned();
        let record = FilterRecord::new(&creator.dialog.title, &creator.dialog.filter_text());
        self.update_settings(cx, |s| {
            let mut rows = filters::load(s);
            rows.push(record);
            filters::store(s, &rows);
        });
    }

    /// Whether the filter creator's list is open (Escape closes it first).
    pub(super) fn close_filter_creator_layer(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(creator) = &mut self.filter_creator else {
            return false;
        };
        if creator.menu.take().is_none() {
            self.filter_creator = None;
        }
        cx.notify();
        true
    }

    fn pick(&mut self, menu: Menu, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(creator) = &mut self.filter_creator else {
            return;
        };
        creator.menu = None;
        // A value field that this hides can't keep the keyboard.
        let hides = match menu {
            Menu::Type(side) if i == 2 => Some(side),
            Menu::Op if BINARY_OPS[i].1.is_empty() => Some(Side::Right),
            _ => None,
        };
        if let Some(side) = hides
            && creator.input(side).focus_handle(cx).is_focused(window)
        {
            window.focus(&creator.title.focus_handle(cx), cx);
        }
        match menu {
            Menu::Op => creator.dialog.op = i,
            Menu::Variable(side) => creator.spec(side).variable = i,
            Menu::Type(side) => {
                if creator.spec(side).kind != i {
                    creator.spec(side).kind = i;
                    creator.spec(side).value.clear();
                    let input = creator.input(side).clone();
                    input.update(cx, |input, cx| input.set_text_and_cursor("", 0, cx));
                }
            }
        }
        cx.notify();
    }

    /// A dropdown of the creator: its button and, when open, its list.
    fn creator_choice(
        &self,
        menu: Menu,
        text: &str,
        items: Vec<&'static str>,
        selected: usize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self
            .filter_creator
            .as_ref()
            .is_some_and(|c| c.menu == Some(menu));
        let id = SharedString::from(format!("creator-{menu:?}"));
        let mut b = button(id.clone(), format!("{text} ▾"), enabled).min_w(px(120.0));
        if enabled {
            b = b.on_click(cx.listener(move |this, _, _, cx| {
                if let Some(creator) = &mut this.filter_creator {
                    // This click's mouse-down may just have closed it.
                    let just_closed = creator.menu_closed.take().is_some_and(|(m, at)| {
                        m == menu && at.elapsed() < std::time::Duration::from_millis(500)
                    });
                    creator.menu = if creator.menu == Some(menu) || just_closed {
                        None
                    } else {
                        Some(menu)
                    };
                    cx.notify();
                }
            }));
        }
        let mut list = div()
            .id(SharedString::from(format!("{id}-list")))
            .min_w(px(160.0))
            .max_h(px(200.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(2.0));
        if open {
            for (i, item) in items.into_iter().enumerate() {
                let hover = color(CONTROL_HOVER);
                list = list.child(
                    div()
                        .id(("creator-item", i))
                        .px(px(8.0))
                        .py(px(2.0))
                        .cursor_pointer()
                        .when(selected == i, |r| r.bg(color(0x1e5a75)))
                        .hover(move |s| s.bg(hover))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.pick(menu, i, window, cx)),
                        )
                        .child(item),
                );
            }
        }
        div().flex().flex_col().child(b).when(open, |d| {
            d.child(
                deferred(
                    anchored()
                        .offset(gpui::point(px(0.0), px(28.0)))
                        .snap_to_window()
                        .child(
                            div()
                                .mt(px(2.0))
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(color(BORDER))
                                .bg(color(0x2b2b2b))
                                .shadow_md()
                                .occlude()
                                .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                                    if let Some(creator) = &mut this.filter_creator
                                        && creator.menu == Some(menu)
                                    {
                                        creator.menu = None;
                                        creator.menu_closed =
                                            Some((menu, std::time::Instant::now()));
                                        cx.notify();
                                    }
                                }))
                                .child(list),
                        ),
                )
                .with_priority(2),
            )
        })
    }

    /// One side of the expression: its type and a value or a variable.
    fn creator_value(&self, side: Side, enabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(creator) = &self.filter_creator else {
            return div();
        };
        let spec = match side {
            Side::Left => &creator.dialog.left,
            Side::Right => &creator.dialog.right,
        };
        let (kind, variable) = (spec.kind, spec.variable);
        let input = creator.input(side).clone();
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .when(!enabled, |r| r.opacity(0.5))
            .child(self.creator_choice(
                Menu::Type(side),
                VALUE_TYPES[kind],
                VALUE_TYPES.to_vec(),
                kind,
                enabled,
                cx,
            ));
        if kind == 2 {
            row = row.child(self.creator_choice(
                Menu::Variable(side),
                IDENTIFIERS[variable].1,
                IDENTIFIERS.iter().map(|(_, d, _)| *d).collect(),
                variable,
                enabled,
                cx,
            ));
        } else {
            row = row.child(
                field_frame(
                    SharedString::from(format!("creator-value-{side:?}")),
                    enabled,
                )
                .w(px(220.0))
                .when(enabled, |f| f.child(input)),
            );
        }
        row
    }

    /// The filter creator, over the settings.
    pub(super) fn filter_creator_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        let creator = self.filter_creator.as_ref()?;
        let op = creator.dialog.op;
        let right_enabled = !BINARY_OPS[op].1.is_empty();
        let panel = div()
            .w(px(460.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(color(BORDER))
            .bg(color(WINDOW_BG))
            .child(div().text_size(px(15.0)).child("Channel Filter Creator"))
            .child(field_frame("creator-title", true).child(creator.title.clone()))
            .child(self.creator_value(Side::Left, true, cx))
            .child(div().flex().child(self.creator_choice(
                Menu::Op,
                BINARY_OPS[op].0,
                BINARY_OPS.iter().map(|(n, _)| *n).collect(),
                op,
                true,
                cx,
            )))
            .child(self.creator_value(Side::Right, right_enabled, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(link("creator-help", "variable help", VARIABLE_HELP))
                    .child(div().flex_1())
                    .child(
                        button("creator-ok", "Ok", true)
                            .on_click(cx.listener(|this, _, _, cx| this.finish_filter_creator(cx))),
                    )
                    .child(
                        button("creator-cancel", "Cancel", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.filter_creator = None;
                                cx.notify();
                            },
                        )),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x0000_0080))
                .occlude()
                .child(panel),
        )
    }
}
