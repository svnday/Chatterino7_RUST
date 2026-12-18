//! The Accounts page (`AccountsPage.cpp`): a "Twitch" heading over the
//! accounts; Add opens the login dialog in the main window, Remove drops
//! the selected account (`TwitchAccountManager::removeUser`).

use chatterino_session::accounts::{self, StoredAccount};
use chatterino_settings::Settings;
use gpui::{Context, Div, div, prelude::*, px};

use super::SettingsWindow;
use super::widgets::{color, *};

#[derive(Default)]
pub(super) struct AccountsPage {
    /// The selected account's key under `/accounts`.
    selected: Option<String>,
}

/// The page matches a search for one of the account names.
pub(super) fn matches(settings: &Settings, query: &str) -> bool {
    let query = query.to_lowercase();
    accounts::list(settings)
        .iter()
        .any(|a| a.username.to_lowercase().contains(&query))
}

impl SettingsWindow {
    pub(super) fn accounts_page(&mut self, cx: &mut Context<Self>) -> Div {
        let list: Vec<StoredAccount> = self.settings(cx).map(accounts::list).unwrap_or_default();
        let selected = self
            .accounts
            .selected
            .clone()
            .filter(|key| list.iter().any(|a| &a.key == key));
        let mut rows = div()
            .id("accounts-list")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .bg(color(WINDOW_BG))
            .p(px(4.0));
        if !list.is_empty() {
            rows = rows.child(div().text_size(px(18.0)).py(px(4.0)).child("Twitch"));
        }
        for (i, account) in list.into_iter().enumerate() {
            let is_selected = selected.as_deref() == Some(account.key.as_str());
            let key = account.key.clone();
            rows = rows.child(
                div()
                    .id(("account", i))
                    .px(px(6.0))
                    .py(px(3.0))
                    .cursor_pointer()
                    .when(is_selected, |r| r.bg(color(0x1e5a75)))
                    .when(!is_selected, |r| r.hover(|s| s.bg(color(CONTROL_HOVER))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.accounts.selected = Some(key.clone());
                        cx.notify();
                    }))
                    .child(account.username),
            );
        }
        let has_selection = selected.is_some();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(button("accounts-add", "Add", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(chat) = this.chat.upgrade() {
                                chat.update(cx, |chat, cx| chat.open_login(None, cx));
                            }
                            // The dialog is in the main window: bring it up.
                            let main = cx
                                .windows()
                                .into_iter()
                                .find_map(|w| w.downcast::<super::ChatWindow>());
                            if let Some(main) = main {
                                let _ = main.update(cx, |_, window, _| window.activate_window());
                            }
                        },
                    )))
                    .child(
                        button("accounts-remove", "Remove", has_selection)
                            .when(has_selection, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| this.remove_account(cx)))
                            }),
                    ),
            )
            .child(rows)
    }

    fn remove_account(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.accounts.selected.take() else {
            return;
        };
        let Some(account) = self
            .settings(cx)
            .and_then(|s| accounts::list(s).into_iter().find(|a| a.key == key))
        else {
            return;
        };
        self.update_settings(cx, |s| accounts::remove(s, &account));
    }
}
