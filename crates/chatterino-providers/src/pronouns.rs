//! User pronouns from <https://pronouns.alejo.io>, for the user card.
//!
//! Ported from `providers/pronouns/Pronouns.cpp`, `UserPronouns.cpp` and
//! `alejo/PronounsAlejoApi.cpp`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::{FetchError, get_text};

const API_URL: &str = "https://api.pronouns.alejo.io/v1";

/// One entry of alejo.io's pronoun list (`PronounEntry`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PronounEntry {
    pub subject: String,
    pub object: String,
    pub singular: bool,
}

/// `AlejoApi::loadAvailablePronouns`: the list from `GET /pronouns`,
/// skipping malformed entries.
pub fn parse_pronoun_list(root: &Value) -> HashMap<String, PronounEntry> {
    let mut pronouns = HashMap::new();
    let Some(root) = root.as_object() else {
        return pronouns;
    };
    for (id, entry) in root {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
        let (subject, object) = (text("subject"), text("object"));
        if subject.is_empty() || object.is_empty() {
            tracing::warn!("Pronoun {id} was malformed: {entry}");
            continue;
        }
        pronouns.insert(
            id.clone(),
            PronounEntry {
                subject: subject.to_owned(),
                object: object.to_owned(),
                singular: entry
                    .get("singular")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
        );
    }
    pronouns
}

/// `AlejoApi::parsePronoun`: a user's pronouns as shown, e.g. `He/Him`,
/// `She/They` or `Any`. `None` means unspecified.
pub fn parse_user_pronouns(
    user: &Value,
    pronouns: &HashMap<String, PronounEntry>,
) -> Option<String> {
    let main = pronouns.get(user.get("pronoun_id")?.as_str()?)?;
    match user.get("alt_pronoun_id").and_then(Value::as_str) {
        None if main.singular => Some(main.subject.clone()),
        None => Some(format!("{}/{}", main.subject, main.object)),
        Some(alt) => pronouns
            .get(alt)
            .map(|alt| format!("{}/{}", main.subject, alt.subject)),
    }
}

/// The pronoun list and the users already looked up (`Pronouns`). Cheap
/// to clone; clones share their state.
#[derive(Debug, Clone, Default)]
pub struct Pronouns {
    list: Arc<Mutex<HashMap<String, PronounEntry>>>,
    /// Pronouns by login; `None` is unspecified.
    saved: Arc<Mutex<HashMap<String, Option<String>>>>,
}

impl Pronouns {
    /// `Pronouns::getUserPronoun`: `Ok(None)` when the user hasn't set
    /// any. The pronoun list is loaded on first use (the C++ loads it at
    /// startup and fails lookups until it has arrived).
    pub async fn get_user_pronouns(
        &self,
        client: &reqwest::Client,
        login: &str,
    ) -> Result<Option<String>, FetchError> {
        if let Some(cached) = self
            .saved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(login)
        {
            return Ok(cached.clone());
        }
        if self
            .list
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        {
            let text = get_text(client, &format!("{API_URL}/pronouns"), |r| r).await?;
            let list = parse_pronoun_list(&serde_json::from_str(&text)?);
            *self.list.lock().unwrap_or_else(|e| e.into_inner()) = list;
        }
        let pronouns = match get_text(client, &format!("{API_URL}/users/{login}"), |r| r).await {
            Ok(text) => {
                let user: Value = serde_json::from_str(&text)?;
                parse_user_pronouns(&user, &self.list.lock().unwrap_or_else(|e| e.into_inner()))
            }
            // alejo.io answers 404 when the user has no pronouns set.
            Err(FetchError::NotFound) => None,
            Err(err) => {
                tracing::warn!("alejo.io failed for {login}: {err}");
                return Err(err);
            }
        };
        tracing::debug!("Caching pronoun {pronouns:?} for user {login}");
        self.saved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(login.to_owned(), pronouns.clone());
        Ok(pronouns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> HashMap<String, PronounEntry> {
        parse_pronoun_list(&json!({
            "hehim": {"name": "hehim", "subject": "He", "object": "Him", "singular": false},
            "theythem": {"name": "theythem", "subject": "They", "object": "Them", "singular": false},
            "any": {"name": "any", "subject": "Any", "object": "Any", "singular": true},
            "broken": {"name": "broken", "subject": "", "object": "X", "singular": false}
        }))
    }

    #[test]
    fn parses_the_list_and_users() {
        let list = list();
        assert_eq!(list.len(), 3, "malformed entries are skipped");
        let user = |main: Value, alt: Value| {
            parse_user_pronouns(
                &json!({"channel_login": "x", "pronoun_id": main, "alt_pronoun_id": alt}),
                &list,
            )
        };
        assert_eq!(user(json!("hehim"), Value::Null).as_deref(), Some("He/Him"));
        assert_eq!(user(json!("any"), Value::Null).as_deref(), Some("Any"));
        assert_eq!(
            user(json!("hehim"), json!("theythem")).as_deref(),
            Some("He/They")
        );
        assert_eq!(user(json!("hehim"), json!("unknown")), None);
        assert_eq!(user(json!("unknown"), Value::Null), None);
        assert_eq!(user(Value::Null, Value::Null), None);
    }
}
