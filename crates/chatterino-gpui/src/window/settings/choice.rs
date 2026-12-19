//! A dropdown (`QComboBox`) for page controls that aren't setting rows:
//! a button showing the current text, and a list under it while open.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Context, Div, SharedString, Window, anchored, deferred, div, prelude::*, px};

use super::SettingsWindow;
use super::widgets::{color, *};

/// What a pick does.
pub(super) type OnPick =
    Rc<dyn Fn(&mut SettingsWindow, usize, &mut Window, &mut Context<SettingsWindow>)>;

/// Which dropdown is open, and which one a click outside last closed.
#[derive(Default)]
pub(super) struct ChoiceState {
    open: Option<SharedString>,
    closed: Option<(SharedString, Instant)>,
}

impl SettingsWindow {
    /// Closes an open dropdown list; whether one was open (Escape).
    pub(super) fn close_choice(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.choice.open.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn choice(
        &self,
        key: impl Into<SharedString>,
        text: &str,
        items: Vec<SharedString>,
        selected: Option<usize>,
        enabled: bool,
        on_pick: OnPick,
        cx: &mut Context<Self>,
    ) -> Div {
        let key: SharedString = key.into();
        let open = self.choice.open.as_ref() == Some(&key);
        let mut b = button(key.clone(), format!("{text} ▾"), enabled);
        if enabled {
            let key = key.clone();
            b = b.on_click(cx.listener(move |this, _, _, cx| {
                // This click's mouse-down may just have closed it.
                let just_closed =
                    this.choice.closed.take().is_some_and(|(k, at)| {
                        k == key && at.elapsed() < Duration::from_millis(500)
                    });
                this.choice.open = if this.choice.open.as_ref() == Some(&key) || just_closed {
                    None
                } else {
                    Some(key.clone())
                };
                cx.notify();
            }));
        }
        let mut d = div().flex().flex_col().child(b);
        if open {
            let mut list = div()
                .id(SharedString::from(format!("{key}-list")))
                .min_w(px(80.0))
                .max_h(px(220.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py(px(2.0));
            for (i, item) in items.into_iter().enumerate() {
                let hover = color(CONTROL_HOVER);
                let on_pick = on_pick.clone();
                list = list.child(
                    div()
                        .id(("choice-item", i))
                        .px(px(8.0))
                        .py(px(2.0))
                        .cursor_pointer()
                        .when(selected == Some(i), |r| r.bg(color(0x1e5a75)))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choice.open = None;
                            on_pick(this, i, window, cx);
                            cx.notify();
                        }))
                        .child(item),
                );
            }
            let key = key.clone();
            d = d.child(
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
                                    if this.choice.open.as_ref() == Some(&key) {
                                        this.choice.open = None;
                                        this.choice.closed = Some((key.clone(), Instant::now()));
                                        cx.notify();
                                    }
                                }))
                                .child(list),
                        ),
                )
                .with_priority(1),
            );
        }
        d
    }
}
