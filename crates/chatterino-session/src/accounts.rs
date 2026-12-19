//! Saved Twitch accounts. Tokens live in the OS keychain (Windows
//! Credential Manager, macOS Keychain, Secret Service on Linux); only the
//! login name is stored in the app's settings.

use chatterino_settings::{Settings, keys};

const SERVICE: &str = "chatterino-rust";

/// Chatterino's browser login page. After logging in with Twitch it shows
/// the login info to copy, which "Paste login info" reads from the clipboard.
pub const LOGIN_PAGE: &str = "https://chatterino.com/client_login";

/// A logged-in account.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub user_id: String,
    /// The Twitch application the token was issued to; Helix calls need it.
    pub client_id: String,
    pub token: String,
}

impl std::fmt::Debug for Account {
    // Never print the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

/// What is stored in the keychain entry.
#[derive(serde::Serialize, serde::Deserialize)]
struct Secret {
    token: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    client_id: String,
}

/// Reads the account for `login` from the keychain.
pub fn load(login: &str) -> Option<Account> {
    let entry = keyring::Entry::new(SERVICE, login).ok()?;
    let stored = match entry.get_password() {
        Ok(stored) => stored,
        Err(err) => {
            tracing::warn!("could not read token for {login}: {err}");
            return None;
        }
    };
    let secret: Secret = serde_json::from_str(&stored).ok()?;
    Some(Account {
        login: login.to_owned(),
        user_id: secret.user_id,
        client_id: secret.client_id,
        token: secret.token,
    })
}

/// Saves the account in the keychain.
pub fn save(account: &Account) -> Result<(), String> {
    let secret = Secret {
        token: account.token.clone(),
        user_id: account.user_id.clone(),
        client_id: account.client_id.clone(),
    };
    let json = serde_json::to_string(&secret).map_err(|e| e.to_string())?;
    keyring::Entry::new(SERVICE, &account.login)
        .and_then(|e| e.set_password(&json))
        .map_err(|e| e.to_string())
}

/// Removes the account from the keychain.
pub fn forget(login: &str) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, login) {
        let _ = entry.delete_credential();
    }
}

/// An account from `TWITCH_LOGIN`/`TWITCH_TOKEN` (and optionally
/// `TWITCH_USER_ID`/`TWITCH_CLIENT_ID`, which Helix calls need), for
/// development.
pub fn from_env() -> Option<Account> {
    let login = std::env::var("TWITCH_LOGIN").ok()?;
    let token = std::env::var("TWITCH_TOKEN").ok()?;
    (!login.is_empty() && !token.is_empty()).then(|| Account {
        login: login.to_lowercase(),
        user_id: std::env::var("TWITCH_USER_ID").unwrap_or_default(),
        client_id: std::env::var("TWITCH_CLIENT_ID").unwrap_or_default(),
        token: chatterino_twitch::auth::clean_token(&token),
    })
}

/// Login info copied from [`LOGIN_PAGE`], in the same
/// `oauth_token=...;client_id=...;username=...;user_id=...` format the C++
/// Chatterino reads (`src/widgets/dialogs/LoginDialog.cpp`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PastedLogin {
    pub oauth_token: String,
    pub client_id: String,
    pub username: String,
    pub user_id: String,
}

impl PastedLogin {
    /// Parses clipboard text. Returns the names of missing fields on failure.
    pub fn parse(text: &str) -> Result<Self, Vec<&'static str>> {
        let mut info = Self::default();
        for (key, value) in text
            .trim()
            .split(';')
            .filter_map(|part| part.split_once('='))
        {
            let value = value.trim().to_owned();
            match key.trim() {
                "oauth_token" => info.oauth_token = value,
                "client_id" => info.client_id = value,
                "username" => info.username = value,
                "user_id" => info.user_id = value,
                other => tracing::warn!("unknown key in login info: {other}"),
            }
        }
        let missing: Vec<&'static str> = [
            ("username", &info.username),
            ("user ID", &info.user_id),
            ("client ID", &info.client_id),
            ("OAuth token", &info.oauth_token),
        ]
        .into_iter()
        .filter(|(_, v)| v.is_empty())
        .map(|(name, _)| name)
        .collect();
        if missing.is_empty() {
            Ok(info)
        } else {
            Err(missing)
        }
    }
}

/// `ANONYMOUS_USERNAME_LABEL`: the account switcher's "not logged in" row.
pub const ANONYMOUS_USERNAME_LABEL: &str = " - anonymous - ";

/// An account in the settings' account list (`/accounts/uid<id>`), like
/// `TwitchAccountManager::reloadUsers` reads it. The token stays in the
/// keychain; a `oauthToken` written by the C++ app is still read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredAccount {
    /// The object's key under `/accounts`, normally `uid<user id>`.
    pub key: String,
    pub username: String,
    pub user_id: String,
    pub client_id: String,
}

/// The accounts in settings, sorted by name (`Account::operator<`), one per
/// name (`addUser`).
pub fn list(settings: &Settings) -> Vec<StoredAccount> {
    let mut out: Vec<StoredAccount> = Vec::new();
    for key in settings.object_keys("/accounts") {
        if key == "current" {
            continue;
        }
        let get = |field: &str| {
            settings
                .get_raw(&format!("/accounts/{key}/{field}"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let (username, user_id, client_id) = (get("username"), get("userID"), get("clientID"));
        if username.is_empty() || user_id.is_empty() || client_id.is_empty() {
            continue;
        }
        if out
            .iter()
            .any(|a| a.username.eq_ignore_ascii_case(&username))
        {
            continue;
        }
        out.push(StoredAccount {
            key,
            username,
            user_id,
            client_id,
        });
    }
    out.sort_by(|a, b| a.username.cmp(&b.username));
    out
}

/// `TwitchAccountManager::currentUsername` (`/accounts/current`).
pub fn current_username(settings: &Settings) -> String {
    settings.get(&keys::CURRENT_ACCOUNT)
}

/// Makes `username` the current account; an empty name is anonymous.
pub fn set_current(settings: &mut Settings, username: &str) {
    settings.set(&keys::CURRENT_ACCOUNT, username.to_owned());
}

/// The current account with its token, if it is in the list and its token
/// can be read.
pub fn load_current(settings: &Settings) -> Option<Account> {
    let current = current_username(settings);
    if current.is_empty() {
        return None;
    }
    let stored = list(settings)
        .into_iter()
        .find(|a| a.username.eq_ignore_ascii_case(&current))?;
    let token = load(&stored.username.to_lowercase())
        .map(|a| a.token)
        .or_else(|| {
            settings
                .get_raw(&format!("/accounts/{}/oauthToken", stored.key))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        })
        .filter(|t| !t.is_empty())?;
    Some(Account {
        login: stored.username.to_lowercase(),
        user_id: stored.user_id,
        client_id: stored.client_id,
        token,
    })
}

/// `logInWithCredentials`: stores the account (token in the keychain, the
/// rest under `/accounts/uid<id>`) and makes it the current one.
pub fn add(settings: &mut Settings, account: &Account) -> Result<(), String> {
    save(account)?;
    let base = format!("/accounts/uid{}", account.user_id);
    settings.set_raw(&format!("{base}/username"), account.login.clone().into());
    settings.set_raw(&format!("{base}/userID"), account.user_id.clone().into());
    settings.set_raw(
        &format!("{base}/clientID"),
        account.client_id.clone().into(),
    );
    set_current(settings, &account.login);
    Ok(())
}

/// `LoginDialog`'s `logInWithCredentials`: checks the four fields, then
/// stores the account and makes it current, and saves the settings.
/// Returns the error to show (missing fields, one per line, or the
/// keychain failure).
pub fn log_in_with_credentials(
    settings: &mut Settings,
    user_id: &str,
    username: &str,
    client_id: &str,
    oauth_token: &str,
) -> Result<(), String> {
    let missing: Vec<&str> = [
        ("Missing user ID", user_id),
        ("Missing username", username),
        ("Missing Client ID", client_id),
        ("Missing OAuth Token", oauth_token),
    ]
    .into_iter()
    .filter(|(_, v)| v.trim().is_empty())
    .map(|(msg, _)| msg)
    .collect();
    if !missing.is_empty() {
        return Err(missing.join("\n"));
    }
    let account = Account {
        login: username.trim().to_lowercase(),
        user_id: user_id.trim().to_owned(),
        client_id: client_id.trim().to_owned(),
        token: chatterino_twitch::auth::clean_token(oauth_token),
    };
    add(settings, &account)
        .map_err(|err| format!("Could not save the account in the credential manager: {err}"))?;
    settings.save();
    Ok(())
}

/// "Paste login info": logs in with the
/// `oauth_token=...;client_id=...;...` text copied from [`LOGIN_PAGE`].
/// The caller reads (and then clears) the clipboard.
pub fn log_in_with_pasted(settings: &mut Settings, text: &str) -> Result<(), String> {
    let info = PastedLogin::parse(text).map_err(|missing| {
        format!(
            "The clipboard doesn't contain login info (missing {}). Log in in the browser and press the copy button on the page first.",
            missing.join(", ")
        )
    })?;
    log_in_with_credentials(
        settings,
        &info.user_id,
        &info.username,
        &info.client_id,
        &info.oauth_token,
    )
}

/// `TwitchAccountManager::removeUser`: drops the account (and its token);
/// removing the current account switches to anonymous.
pub fn remove(settings: &mut Settings, account: &StoredAccount) {
    settings.remove_raw(&format!("/accounts/{}", account.key));
    forget(&account.username.to_lowercase());
    if current_username(settings).eq_ignore_ascii_case(&account.username) {
        set_current(settings, "");
    }
}

/// Moves the single account kept in eframe storage before the account
/// list existed into settings.
pub fn migrate_single_account(settings: &mut Settings, login: &str) {
    if !current_username(settings).is_empty() || !list(settings).is_empty() {
        return;
    }
    let Some(account) = load(login) else {
        return;
    };
    if account.user_id.is_empty() || account.client_id.is_empty() {
        return;
    }
    let base = format!("/accounts/uid{}", account.user_id);
    settings.set_raw(&format!("{base}/username"), account.login.clone().into());
    settings.set_raw(&format!("{base}/userID"), account.user_id.into());
    settings.set_raw(&format!("{base}/clientID"), account.client_id.into());
    set_current(settings, &account.login);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pasted_login_info() {
        let info = PastedLogin::parse(
            "oauth_token=abc123;client_id=cid;username=pajlada;user_id=11148817\n",
        )
        .unwrap();
        assert_eq!(info.oauth_token, "abc123");
        assert_eq!(info.client_id, "cid");
        assert_eq!(info.username, "pajlada");
        assert_eq!(info.user_id, "11148817");
    }

    #[test]
    fn reports_missing_fields() {
        assert_eq!(
            PastedLogin::parse("some random clipboard text"),
            Err(vec!["username", "user ID", "client ID", "OAuth token"])
        );
        assert_eq!(
            PastedLogin::parse("oauth_token=abc;username=me;user_id=1"),
            Err(vec!["client ID"])
        );
    }

    #[test]
    fn debug_hides_token() {
        let account = Account {
            login: "me".into(),
            user_id: "1".into(),
            client_id: "c".into(),
            token: "secret".into(),
        };
        assert!(!format!("{account:?}").contains("secret"));
    }

    #[test]
    fn account_list_matches_reload_users() {
        let mut s = Settings::in_memory();
        for (key, name, id, client) in [
            ("uid2", "zed", "2", "c"),
            ("uid1", "Abc", "1", "c"),
            ("uid3", "", "3", "c"),
            ("uid4", "ABC", "4", "c"),
            ("uid5", "nocid", "5", ""),
        ] {
            s.set_raw(&format!("/accounts/{key}/username"), name.into());
            s.set_raw(&format!("/accounts/{key}/userID"), id.into());
            s.set_raw(&format!("/accounts/{key}/clientID"), client.into());
        }
        set_current(&mut s, "zed");
        let names: Vec<_> = list(&s).into_iter().map(|a| a.username).collect();
        assert_eq!(names, ["Abc", "zed"]);

        // A C++ settings file keeps the token in settings.
        s.set_raw("/accounts/uid2/oauthToken", "tok".into());
        let current = load_current(&s).unwrap();
        assert_eq!(
            (current.login.as_str(), current.token.as_str()),
            ("zed", "tok")
        );

        let zed = list(&s).into_iter().find(|a| a.username == "zed").unwrap();
        remove(&mut s, &zed);
        assert_eq!(current_username(&s), "");
        assert!(load_current(&s).is_none());
        assert_eq!(list(&s).len(), 1);
    }
}
