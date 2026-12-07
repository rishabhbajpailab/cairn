//! Scoped bearer tokens (docs/ingest.md § Auth).
//!
//! Two sources, checked together:
//! - `CAIRN_TOKENS` in `deploy/cairn.env`, as sha256 hashes. Fixed for the life of the process:
//!   `CAIRN_TOKENS="ui:write:<sha256>;me:admin:<sha256>"`
//! - the `api_token` table, managed from the web UI's Integrations page (`crate::tokens`).
//!   Checked from an in-memory copy, so a request never waits on the database: loaded at
//!   startup and updated by every create and revoke.

use crate::error::ApiError;
use axum::http::HeaderMap;
use cairn_domain::Id;
use cairn_store::ApiTokenRow;
use sha2::{Digest, Sha256};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Capture,
    Read,
    Write,
    Admin,
}

impl Scope {
    pub const ALL: [Scope; 4] = [Self::Capture, Self::Read, Self::Write, Self::Admin];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "capture" => Self::Capture,
            "read" => Self::Read,
            "write" => Self::Write,
            "admin" => Self::Admin,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Read => "read",
            Self::Write => "write",
            Self::Admin => "admin",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TokenEntry {
    /// `None` for tokens from `CAIRN_TOKENS`; the `api_token` row id otherwise.
    pub id: Option<Id>,
    pub name: String,
    pub scopes: Vec<Scope>,
    pub sha256: String,
}

impl TokenEntry {
    /// Admin implies all; write implies read and capture ("everything except admin").
    pub fn allows(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
            || self.scopes.contains(&Scope::Admin)
            || (matches!(scope, Scope::Read | Scope::Capture) && self.scopes.contains(&Scope::Write))
    }

    /// Active rows only; unknown scope strings are dropped (they grant nothing).
    pub fn from_row(row: &ApiTokenRow) -> Option<Self> {
        (!row.revoked).then(|| Self {
            id: Some(row.id),
            name: row.name.clone(),
            scopes: row.scopes.iter().filter_map(|s| Scope::parse(s)).collect(),
            sha256: row.sha256.to_lowercase(),
        })
    }
}

#[derive(Debug, Default)]
pub struct TokenSet {
    fixed: Vec<TokenEntry>,
    stored: RwLock<Vec<TokenEntry>>,
}

impl TokenSet {
    pub fn from_env_str(raw: &str) -> Self {
        let fixed = raw
            .split(';')
            .filter_map(|e| {
                let mut parts = e.trim().splitn(3, ':');
                let name = parts.next()?.to_string();
                let scopes = parts.next()?.split(',').filter_map(Scope::parse).collect();
                let sha256 = parts.next()?.to_lowercase();
                Some(TokenEntry { id: None, name, scopes, sha256 })
            })
            .collect();
        Self { fixed, stored: RwLock::default() }
    }

    // std RwLock: never held across an await, and compiles everywhere (incl. wasm32).
    fn stored(&self) -> RwLockReadGuard<'_, Vec<TokenEntry>> {
        self.stored.read().unwrap_or_else(|p| p.into_inner())
    }

    fn stored_mut(&self) -> RwLockWriteGuard<'_, Vec<TokenEntry>> {
        self.stored.write().unwrap_or_else(|p| p.into_inner())
    }

    /// Tokens from `CAIRN_TOKENS`.
    pub fn fixed(&self) -> &[TokenEntry] {
        &self.fixed
    }

    /// Replace the stored tokens with the table's contents (startup).
    pub fn load_stored(&self, rows: &[ApiTokenRow]) {
        *self.stored_mut() = rows.iter().filter_map(TokenEntry::from_row).collect();
    }

    /// Start accepting a token just written to the table.
    pub fn add_stored(&self, row: &ApiTokenRow) {
        if let Some(e) = TokenEntry::from_row(row) {
            let mut stored = self.stored_mut();
            stored.retain(|s| s.id != e.id);
            stored.push(e);
        }
    }

    /// Stop accepting a token just revoked in the table.
    pub fn remove_stored(&self, id: Id) {
        self.stored_mut().retain(|s| s.id != Some(id));
    }

    /// The token presented in `Authorization: Bearer …`, if it is one we know.
    pub fn authenticate(&self, headers: &HeaderMap) -> Result<TokenEntry, ApiError> {
        let value = headers.get(axum::http::header::AUTHORIZATION).ok_or_else(|| {
            ApiError::unauthorized_because("no Authorization header; send `Authorization: Bearer <token>`")
        })?;
        let raw = value
            .to_str()
            .ok()
            .and_then(presented_token)
            .ok_or_else(|| ApiError::unauthorized_because("the Authorization header must be `Bearer <token>`"))?;
        let digest = sha256_hex(raw);
        if let Some(e) = self.fixed.iter().find(|e| e.sha256 == digest) {
            return Ok(e.clone());
        }
        self.stored().iter().find(|e| e.sha256 == digest).cloned().ok_or_else(|| {
            ApiError::unauthorized_because(
                "token not recognised: check it was copied whole and isn't revoked under Integrations",
            )
        })
    }

    /// Like [`authenticate`](Self::authenticate), and the token must allow `scope`.
    pub fn require(&self, headers: &HeaderMap, scope: Scope) -> Result<TokenEntry, ApiError> {
        let entry = self.authenticate(headers)?;
        if entry.allows(scope) { Ok(entry) } else { Err(ApiError::forbidden(scope.as_str())) }
    }

    /// Returns the token name if the bearer token is valid and has `scope`.
    pub fn check(&self, headers: &HeaderMap, scope: Scope) -> Result<String, ApiError> {
        self.require(headers, scope).map(|e| e.name)
    }
}

/// The token in an `Authorization` value. Forgiving about what phones and hand-typed headers
/// get wrong: the scheme in any case (RFC 9110 makes it case-insensitive), stray whitespace
/// around the token, and a bare `cairn_…` token with no scheme at all (the prefix makes it
/// unambiguous). Anything else, such as `Basic …`, is refused.
fn presented_token(value: &str) -> Option<&str> {
    let v = value.trim();
    let token = match v.split_once(char::is_whitespace) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("bearer") => rest.trim(),
        _ if v.starts_with(crate::tokens::TOKEN_PREFIX) => v,
        _ => return None,
    };
    (!token.is_empty() && !token.contains(char::is_whitespace)).then_some(token)
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(tok: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(axum::http::header::AUTHORIZATION, format!("Bearer {tok}").parse().unwrap());
        h
    }

    #[test]
    fn capture_token_cannot_read() {
        let set = TokenSet::from_env_str(&format!("phone:capture:{}", sha256_hex("s3cret")));
        assert_eq!(set.check(&headers("s3cret"), Scope::Capture).unwrap(), "phone");
        assert!(set.check(&headers("s3cret"), Scope::Read).is_err());
        assert!(set.check(&headers("wrong"), Scope::Capture).is_err());
    }

    fn raw_auth(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(axum::http::header::AUTHORIZATION, value.parse().unwrap());
        h
    }

    #[test]
    fn header_is_read_forgivingly_but_never_loosely() {
        let tok = "cairn_0123abcd";
        let set = TokenSet::from_env_str(&format!("phone:capture:{}", sha256_hex(tok)));
        for v in [
            format!("Bearer {tok}"),
            format!("bearer {tok}"),
            format!("BEARER   {tok}  "),
            format!(" Bearer\t{tok}"),
            tok.to_string(),
            format!("  {tok} "),
        ] {
            assert_eq!(set.check(&raw_auth(&v), Scope::Capture).unwrap(), "phone", "{v:?}");
        }
        for v in
            [format!("Basic {tok}"), "Bearer".into(), "Bearer ".into(), format!("Bearer {tok} extra"), "s3cret".into()]
        {
            assert!(set.check(&raw_auth(&v), Scope::Capture).is_err(), "{v:?}");
        }
    }

    #[test]
    fn a_401_says_which_part_failed_without_echoing_the_token() {
        let set = TokenSet::from_env_str("");
        let msg = |h: &HeaderMap| set.authenticate(h).unwrap_err().message;
        assert!(msg(&HeaderMap::new()).contains("no Authorization header"));
        assert!(msg(&raw_auth("Token abc")).contains("must be `Bearer <token>`"));
        let m = msg(&raw_auth("Bearer cairn_secretvalue"));
        assert!(m.contains("not recognised") && !m.contains("secretvalue"), "{m}");
    }

    #[test]
    fn write_token_can_read_and_capture_but_not_admin() {
        let set = TokenSet::from_env_str(&format!("ui:write:{}", sha256_hex("w")));
        for s in [Scope::Read, Scope::Capture, Scope::Write] {
            assert!(set.check(&headers("w"), s).is_ok(), "{s:?}");
        }
        assert!(set.check(&headers("w"), Scope::Admin).is_err());
    }

    fn row(name: &str, scopes: &[&str], secret: &str) -> ApiTokenRow {
        ApiTokenRow {
            id: Id::new(),
            name: name.into(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            sha256: sha256_hex(secret),
            created_at: chrono::Utc::now(),
            revoked: false,
        }
    }

    #[test]
    fn stored_tokens_work_until_removed_and_revoked_rows_never_load() {
        let set = TokenSet::from_env_str("");
        let a = row("phone", &["capture"], "a");
        let gone = ApiTokenRow { revoked: true, ..row("old", &["write"], "b") };
        set.load_stored(&[a.clone(), gone]);
        assert_eq!(set.check(&headers("a"), Scope::Capture).unwrap(), "phone");
        assert!(set.check(&headers("a"), Scope::Read).is_err());
        assert!(set.check(&headers("b"), Scope::Read).is_err(), "revoked rows are not loaded");

        let c = row("feed", &["read"], "c");
        set.add_stored(&c);
        assert!(set.check(&headers("c"), Scope::Read).is_ok());
        set.remove_stored(a.id);
        assert!(set.check(&headers("a"), Scope::Capture).is_err());
        assert!(set.check(&headers("c"), Scope::Read).is_ok(), "others unaffected");
    }
}
