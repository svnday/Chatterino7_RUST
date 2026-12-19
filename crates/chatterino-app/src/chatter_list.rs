//! The chatter list window: broadcaster, moderators, VIPs and chatters
//! of a channel, with a search box. Double click opens a user card.
//!
//! Ported from `widgets/ChatterListWidget.cpp` and `Split::openChatterList`;
//! what the list says is in `chatterino_core::chatter_list`.

use std::sync::mpsc::{Receiver, Sender, channel};

use chatterino_core::chatter_list::{self, Row};
use chatterino_helix::Helix;
pub use chatterino_session::chatter_list::Request;
use chatterino_session::chatter_list::load;
use eframe::egui;
use tokio::runtime::Handle;

struct Popup {
    id: u64,
    channel: String,
    /// The split a double click opens the user card in.
    split: u64,
    query: String,
    /// `None` while loading.
    rows: Option<Vec<Row>>,
    focus: bool,
    open: bool,
}

/// A user card to open (`ChatterListWidget::userClicked`).
pub struct OpenUser {
    pub split: u64,
    pub channel: String,
    pub user: String,
}

pub struct ChatterListPopups {
    popups: Vec<Popup>,
    next_id: u64,
    tx: Sender<(u64, Vec<Row>)>,
    rx: Receiver<(u64, Vec<Row>)>,
}

impl Default for ChatterListPopups {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            popups: Vec::new(),
            next_id: 0,
            tx,
            rx,
        }
    }
}

impl ChatterListPopups {
    /// `Split::openChatterList`.
    pub fn open(&mut self, runtime: &Handle, helix: &Helix, ctx: &egui::Context, req: Request) {
        let id = self.next_id;
        self.next_id += 1;
        let mut popup = Popup {
            id,
            channel: req.channel.clone(),
            split: req.split,
            query: String::new(),
            rows: None,
            focus: true,
            open: true,
        };
        if req.may_list() {
            let (helix, tx, ctx) = (helix.clone(), self.tx.clone(), ctx.clone());
            runtime.spawn(async move {
                let rows = load(&helix, &req).await;
                let _ = tx.send((id, rows));
                ctx.request_repaint();
            });
        } else {
            popup.rows = Some(chatter_list::no_access_rows());
        }
        self.popups.push(popup);
    }

    /// Draws the windows; returns the users double clicked.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<OpenUser> {
        while let Ok((id, rows)) = self.rx.try_recv() {
            if let Some(p) = self.popups.iter_mut().find(|p| p.id == id) {
                p.rows = Some(rows);
            }
        }
        let mut opened = Vec::new();
        for popup in &mut self.popups {
            let mut open = popup.open;
            egui::Window::new(format!("Chatter List - {}", popup.channel))
                .id(egui::Id::unique(("chatter-list", popup.id)))
                .open(&mut open)
                .default_size([300.0, 500.0])
                .resizable(true)
                .collapsible(false)
                .show(ctx, |ui| {
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut popup.query)
                            .hint_text("Search User...")
                            .desired_width(f32::INFINITY),
                    );
                    if popup.focus {
                        input.request_focus();
                        popup.focus = false;
                    }
                    // The "delete" popup hotkey (Escape) closes it.
                    if input.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        popup.open = false;
                    }
                    let Some(rows) = &popup.rows else {
                        ui.label("Loading...");
                        return;
                    };
                    let searching = !popup.query.is_empty();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let accent = ui.visuals().hyperlink_color;
                        if searching {
                            for user in chatter_list::search(rows, &popup.query) {
                                if ui.selectable_label(false, &user).double_clicked() {
                                    opened.push(open_user(popup, &user));
                                }
                            }
                            return;
                        }
                        for row in rows {
                            match row {
                                Row::Label(text) => {
                                    ui.colored_label(accent, text);
                                }
                                Row::User(user) | Row::Text(user) => {
                                    let response = ui.selectable_label(false, user);
                                    if response.double_clicked() && !user.is_empty() {
                                        opened.push(open_user(popup, user));
                                    }
                                }
                                Row::Blank => {
                                    ui.add_space(ui.text_style_height(&egui::TextStyle::Body));
                                }
                            }
                        }
                    });
                });
            popup.open &= open;
        }
        self.popups.retain(|p| p.open);
        opened
    }
}

fn open_user(popup: &Popup, user: &str) -> OpenUser {
    OpenUser {
        split: popup.split,
        channel: popup.channel.clone(),
        user: user.to_owned(),
    }
}
