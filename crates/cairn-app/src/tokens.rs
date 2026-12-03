//! API token management for the web UI's Integrations page (docs/ingest.md § Auth).
//!
//! `GET /api/v1/tokens`, `POST /api/v1/tokens`, `DELETE /api/v1/tokens/{id}`. These are not
//! machine routes, so they sit behind the GitHub sign-in as well as needing a token.
//!
//! Rules:
//! - Managing tokens needs `write`. A token can only hand out scopes it holds itself, so a
//!   write token can create capture/read/write tokens and only an admin token can create (or
//!   revoke) an admin token. Nothing here can raise a token's own access.
//! - The token is generated here from the OS's random source and returned exactly once. Only
//!   its SHA-256 is stored.
//! - Tokens from `CAIRN_TOKENS` are listed but can't be revoked here; they live in
//!   `deploy/cairn.env`.

use crate::auth::{Scope, TokenEntry, sha256_hex};
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Json, Router};
use cairn_domain::Id;
use cairn_store::{ApiTokenRow, StoreError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Prefix on generated tokens, so they're recognisable (and greppable by secret scanners).
pub const TOKEN_PREFIX: &str = "cairn_";
const NAME_MAX: usize = 48;

pub fn routes() -> Router<AppState> {
    use axum::routing::{delete, get};
    Router::new().route("/api/v1/tokens", get(list).post(create)).route("/api/v1/tokens/{id}", delete(revoke))
}

/// Load the `api_token` table into the in-memory token set. Hosts call this at startup and
/// retry until it succeeds; until then only `CAIRN_TOKENS` work.
pub async fn load(st: &AppState) -> Result<usize, StoreError> {
    let rows = st.store.list_api_tokens().await?;
    st.tokens.load_stored(&rows);
    Ok(rows.iter().filter(|r| !r.revoked).count())
}

/// One row of the Integrations list. Never carries a hash.
#[derive(Debug, Serialize)]
pub struct TokenView {
    pub id: Option<Id>,
    pub name: String,
    pub scopes: Vec<String>,
    /// `stored` (made here, revocable) or `config` (`CAIRN_TOKENS`).
    pub source: &'static str,
    pub created_at: Option<DateTime<Utc>>,
    pub revoked: bool,
    /// The token this request was made with.
    pub current: bool,
}

fn view_of_row(row: &ApiTokenRow, caller: &TokenEntry) -> TokenView {
    TokenView {
        id: Some(row.id),
        name: row.name.clone(),
        scopes: row.scopes.clone(),
        source: "stored",
        created_at: Some(row.created_at),
        revoked: row.revoked,
        current: caller.id == Some(row.id),
    }
}

async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let caller = st.tokens.require(&headers, Scope::Write)?;
    let fixed = st.tokens.fixed().iter().map(|e| TokenView {
        id: None,
        name: e.name.clone(),
        scopes: e.scopes.iter().map(|s| s.as_str().to_string()).collect(),
        source: "config",
        created_at: None,
        revoked: false,
        current: caller.id.is_none() && caller.sha256 == e.sha256,
    });
    let rows = st.store.list_api_tokens().await?;
    let tokens: Vec<TokenView> = fixed.chain(rows.iter().map(|r| view_of_row(r, &caller))).collect();
    Ok(Json(json!({ "tokens": tokens, "can_admin": caller.allows(Scope::Admin) })))
}

#[derive(Deserialize)]
struct CreateBody {
    name: String,
    scopes: Vec<String>,
}

/// Validate the requested scopes against what the caller holds. Sorted, deduplicated.
fn grantable(caller: &TokenEntry, requested: &[String]) -> Result<Vec<Scope>, ApiError> {
    if requested.is_empty() {
        return Err(ApiError::bad_request("pick at least one scope"));
    }
    let mut scopes = Vec::new();
    for s in requested {
        let scope = Scope::parse(s.trim())
            .ok_or_else(|| ApiError::bad_request(format!("unknown scope `{s}`: capture | read | write | admin")))?;
        if !caller.allows(scope) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!("your token can't grant `{}`; only a token that has it can", scope.as_str()),
            ));
        }
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    scopes.sort_by_key(|s| Scope::ALL.iter().position(|a| a == s));
    Ok(scopes)
}

fn valid_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    let ok_chars = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '));
    if name.is_empty() || name.chars().count() > NAME_MAX || !ok_chars {
        return Err(ApiError::bad_request(format!(
            "name must be 1–{NAME_MAX} characters: letters, digits, spaces, `-`, `_` or `.`"
        )));
    }
    Ok(name.to_string())
}

/// 32 bytes from the OS's random source, hex-encoded, with [`TOKEN_PREFIX`].
fn generate() -> Result<String, ApiError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| {
        tracing::error!(error = %e, "no random source for token generation");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "random_unavailable", "couldn't generate a token")
    })?;
    Ok(format!("{TOKEN_PREFIX}{}", hex::encode(bytes)))
}

async fn create(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let caller = st.tokens.require(&headers, Scope::Write)?;
    let name = valid_name(&body.name)?;
    let scopes = grantable(&caller, &body.scopes)?;
    // Names label captures (`source.label`), so keep them unambiguous among working tokens.
    let rows = st.store.list_api_tokens().await?;
    let taken = st
        .tokens
        .fixed()
        .iter()
        .map(|e| e.name.as_str())
        .chain(rows.iter().filter(|r| !r.revoked).map(|r| r.name.as_str()));
    if taken.into_iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "name_taken",
            format!("a token named `{name}` already exists"),
        ));
    }
    let token = generate()?;
    let row = ApiTokenRow {
        id: Id::new(),
        name,
        scopes: scopes.iter().map(|s| s.as_str().to_string()).collect(),
        sha256: sha256_hex(&token),
        created_at: Utc::now(),
        revoked: false,
    };
    st.store.create_api_token(row.clone()).await?;
    st.tokens.add_stored(&row);
    tracing::info!(name = %row.name, scopes = ?row.scopes, by = %caller.name, "api token created");
    Ok((StatusCode::CREATED, Json(json!({ "token": token, "entry": view_of_row(&row, &caller) }))))
}

async fn revoke(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let caller = st.tokens.require(&headers, Scope::Write)?;
    let id: Id = id.parse().map_err(|_| ApiError::bad_request("invalid id"))?;
    let rows = st.store.list_api_tokens().await?;
    let row = rows.iter().find(|r| r.id == id).ok_or_else(|| ApiError::not_found(format!("token {id}")))?;
    if row.scopes.iter().any(|s| s == Scope::Admin.as_str()) && !caller.allows(Scope::Admin) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "forbidden", "only an admin token can revoke an admin token"));
    }
    if !row.revoked {
        st.store.revoke_api_token(id).await?;
    }
    st.tokens.remove_stored(id);
    tracing::info!(name = %row.name, by = %caller.name, "api token revoked");
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use crate::api::router;
    use crate::testing::{call, harness};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};

    fn req(method: &str, path: &str, token: &str, body: Option<Value>) -> Request<Body> {
        let b = Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}"));
        match body {
            Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        }
    }

    #[tokio::test]
    async fn create_use_list_and_revoke_a_capture_token() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let (status, body) = call(
            app.clone(),
            req("POST", "/api/v1/tokens", "ui", Some(json!({ "name": "Shortcut", "scopes": ["capture"] }))),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let token = body["token"].as_str().unwrap().to_string();
        assert!(token.starts_with("cairn_") && token.len() == 6 + 64, "{token}");
        assert!(body["entry"].get("sha256").is_none(), "hashes never leave the server");

        // Works at once, with exactly the scopes it was given.
        let cap = Request::post("/api/v1/capture")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from("hi"))
            .unwrap();
        assert_eq!(call(app.clone(), cap).await.0, StatusCode::ACCEPTED);
        assert_eq!(h.spool.drain().pop().unwrap().capture.source.label.as_deref(), Some("Shortcut"));
        assert_eq!(call(app.clone(), req("GET", "/api/v1/types", &token, None)).await.0, StatusCode::FORBIDDEN);

        // Only the hash is stored.
        let rows = cairn_store::Store::list_api_tokens(&*h.store).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sha256, crate::auth::sha256_hex(&token));

        let (status, list) = call(app.clone(), req("GET", "/api/v1/tokens", "ui", None)).await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<(&str, &str, bool)> = list["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| (t["name"].as_str().unwrap(), t["source"].as_str().unwrap(), t["current"].as_bool().unwrap()))
            .collect();
        assert!(names.contains(&("ui", "config", true)), "{names:?}");
        assert!(names.contains(&("Shortcut", "stored", false)), "{names:?}");
        assert_eq!(list["can_admin"], false);
        assert!(!list.to_string().contains(&crate::auth::sha256_hex(&token)), "no hashes in the list");

        let id = body["entry"]["id"].as_str().unwrap();
        let (status, _) = call(app.clone(), req("DELETE", &format!("/api/v1/tokens/{id}"), "ui", None)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let cap = Request::post("/api/v1/capture")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from("hi"))
            .unwrap();
        assert_eq!(call(app.clone(), cap).await.0, StatusCode::UNAUTHORIZED, "revoked at once");
        let (_, list) = call(app, req("GET", "/api/v1/tokens", "ui", None)).await;
        assert!(list["tokens"].as_array().unwrap().iter().any(|t| t["name"] == "Shortcut" && t["revoked"] == true));
    }

    #[tokio::test]
    async fn tokens_cannot_grant_more_than_they_hold() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let mk = |tok: &str, scopes: Value| {
            req("POST", "/api/v1/tokens", tok, Some(json!({ "name": "x", "scopes": scopes })))
        };
        assert_eq!(
            call(app.clone(), mk("cap", json!(["capture"]))).await.0,
            StatusCode::FORBIDDEN,
            "capture can't manage"
        );
        let (status, body) = call(app.clone(), mk("ui", json!(["admin"]))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "write can't mint admin: {body}");
        assert_eq!(call(app.clone(), mk("ui", json!(["root"]))).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(app.clone(), mk("ui", json!([]))).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(app.clone(), mk("nope", json!(["read"]))).await.0, StatusCode::UNAUTHORIZED);
        assert!(cairn_store::Store::list_api_tokens(&*h.store).await.unwrap().is_empty());

        // An admin token can mint an admin token, and only an admin can revoke it.
        let (status, body) = call(app.clone(), mk("adm", json!(["admin", "admin"]))).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body["entry"]["scopes"], json!(["admin"]));
        let path = format!("/api/v1/tokens/{}", body["entry"]["id"].as_str().unwrap());
        assert_eq!(call(app.clone(), req("DELETE", &path, "ui", None)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(app, req("DELETE", &path, "adm", None)).await.0, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn names_are_checked_and_unique_among_working_tokens() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let mk = |name: &str| req("POST", "/api/v1/tokens", "ui", Some(json!({ "name": name, "scopes": ["read"] })));
        assert_eq!(call(app.clone(), mk("  ")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(app.clone(), mk("a:b;c")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(app.clone(), mk("PHONE")).await.0, StatusCode::CONFLICT, "clashes with CAIRN_TOKENS");
        let (_, body) = call(app.clone(), mk("feed")).await;
        assert_eq!(call(app.clone(), mk("Feed")).await.0, StatusCode::CONFLICT);
        let path = format!("/api/v1/tokens/{}", body["entry"]["id"].as_str().unwrap());
        call(app.clone(), req("DELETE", &path, "ui", None)).await;
        assert_eq!(call(app.clone(), mk("feed")).await.0, StatusCode::CREATED, "a revoked name can be reused");
        assert_eq!(call(app, req("DELETE", "/api/v1/tokens/not-an-id", "ui", None)).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn load_reads_the_table_into_the_token_set() {
        let h = harness();
        let row = cairn_store::ApiTokenRow {
            id: cairn_domain::Id::new(),
            name: "old".into(),
            scopes: vec!["read".into()],
            sha256: crate::auth::sha256_hex("persisted"),
            created_at: chrono::Utc::now(),
            revoked: false,
        };
        use cairn_store::Store;
        h.store.create_api_token(row).await.unwrap();
        let app = router().with_state(h.state.clone());
        assert_eq!(call(app.clone(), req("GET", "/api/v1/types", "persisted", None)).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(super::load(&h.state).await.unwrap(), 1);
        assert_eq!(call(app, req("GET", "/api/v1/types", "persisted", None)).await.0, StatusCode::OK);
    }
}
