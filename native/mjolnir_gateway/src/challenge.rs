//! HTTP-01 answers for the orders this process has open. The issuer puts one
//! in, the listeners read it, and nothing is written to disk.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Longest token either side handles.
pub const TOKEN_MAX: usize = 128;

/// A token has the base64url alphabet of RFC 8555 8.1. It is also a file name
/// under the webroot, so nothing else may pass.
pub fn is_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= TOKEN_MAX
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Default)]
pub struct Challenges {
    answers: Arc<Mutex<HashMap<String, String>>>,
}

impl Challenges {
    /// Answer `token` until the returned guard is dropped, however the attempt
    /// that holds it ends. `None` when the token is not one a client can ask for.
    pub fn plant(&self, token: &str, key_authorization: &str) -> Option<Planted> {
        if !is_token(token) {
            return None;
        }
        self.lock()
            .insert(token.to_owned(), key_authorization.to_owned());
        Some(Planted {
            table: self.clone(),
            token: token.to_owned(),
        })
    }

    pub fn answer(&self, token: &str) -> Option<String> {
        self.lock().get(token).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.answers.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Planted {
    table: Challenges,
    token: String,
}

impl Drop for Planted {
    fn drop(&mut self) {
        self.table.lock().remove(&self.token);
    }
}

/// The table of this process. The issuer writes it and every listener reads it.
pub fn table() -> &'static Challenges {
    static TABLE: OnceLock<Challenges> = OnceLock::new();
    TABLE.get_or_init(Challenges::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_there_as_long_as_its_guard() {
        let table = Challenges::default();
        let planted = table.plant("tok", "tok.thumb").unwrap();
        assert_eq!(table.answer("tok").as_deref(), Some("tok.thumb"));
        assert_eq!(table.answer("other"), None);
        drop(planted);
        assert_eq!(table.answer("tok"), None);

        let inside = table.clone();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _planted = inside.plant("tok", "x").unwrap();
            assert!(inside.answer("tok").is_some());
            panic!("the attempt");
        }));
        assert!(panicked.is_err());
        assert_eq!(table.answer("tok"), None);
    }

    #[test]
    fn only_a_token_a_client_can_ask_for_is_planted() {
        let table = Challenges::default();
        for bad in ["", "a/b", "..", "a.b", "a b", "é", &"a".repeat(129)] {
            assert!(table.plant(bad, "x").is_none(), "{bad:?}");
            assert_eq!(table.answer(bad), None);
        }
        assert!(table.plant(&"a".repeat(128), "x").is_some());
        assert!(table.plant("Ab0-_z", "x").is_some());
    }
}
