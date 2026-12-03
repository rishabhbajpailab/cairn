//! Persistence boundary. Everything outside this crate talks to `dyn Store`.
//!
//! - [`MemStore`]: in-memory implementation, used by unit tests across the workspace.
//! - [`SurrealHttpStore`]: SurrealDB 3.x/4.x over HTTP `/rpc` (ADR 0011), generic over a
//!   [`cairn_http::HttpTransport`] so it runs in Workers and in native tests.
//!
//! Invariant: every mutation goes through [`Store::apply`], which persists the change *and*
//! appends to the ops log in one transaction. Captures are the one exception: they are
//! written with [`Store::put_capture`] so ingest can never be blocked by op validation.

mod mem;
mod surreal_cbor;
mod surreal_http;

pub use mem::MemStore;
pub use surreal_http::{AuthLevel, SchemaFile, SurrealConfig, SurrealHttpStore};

use async_trait::async_trait;
use cairn_domain::{Capture, Edge, Id, Item, Op, Query, View};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("forbidden op: {0}")]
    Forbidden(String),
    #[error("invalid query: {0}")]
    InvalidQuery(String),
    #[error("not implemented yet: {0}")]
    Unimplemented(&'static str),
    #[error("database error: {0}")]
    Db(String),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Result of applying a batch of ops: the batch id is the undo unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub batch: Id,
    pub count: usize,
}

#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// Apply ops atomically and append them to the ops log. Rejects `ItemPurge` unless the
    /// actor is `Actor::Gc`.
    async fn apply(&self, ops: Vec<Op>) -> Result<Applied>;

    async fn get_item(&self, id: Id) -> Result<Option<Item>>;

    /// `now` is explicit so relative times resolve deterministically (dry-runs, tests).
    async fn query_items(&self, query: &Query, now: DateTime<Utc>) -> Result<Vec<Item>>;

    /// All edges touching `id`, in either direction.
    async fn edges_of(&self, id: Id) -> Result<Vec<Edge>>;

    async fn get_view(&self, id: Id) -> Result<Option<View>>;

    /// Store a raw capture. Must not validate the body (invariant 1).
    async fn put_capture(&self, capture: Capture) -> Result<()>;

    async fn resolve_capture(&self, id: Id, item: Option<Id>, error: Option<String>) -> Result<()>;

    /// GC: delete resolved raw captures received before `before`. Returns how many were deleted.
    /// Unresolved captures are never deleted automatically.
    async fn purge_resolved_captures(&self, before: DateTime<Utc>) -> Result<usize>;

    /// Every stored API token, revoked ones included, oldest first.
    async fn list_api_tokens(&self) -> Result<Vec<ApiTokenRow>>;

    /// Store a new token. `Conflict` if its hash is already stored.
    async fn create_api_token(&self, token: ApiTokenRow) -> Result<()>;

    /// Mark a token revoked. Rows are kept so the list shows what existed. `NotFound` if missing.
    async fn revoke_api_token(&self, id: Id) -> Result<()>;
}

/// An API token kept in the `api_token` table (docs/ingest.md § Auth). Only the SHA-256 of
/// the token is stored; the token itself is shown once, when it's created. Like captures,
/// tokens are not graph data, so they're written directly rather than through `apply`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiTokenRow {
    pub id: Id,
    pub name: String,
    pub scopes: Vec<String>,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub revoked: bool,
}

/// Shared check used by every implementation before persisting.
pub(crate) fn check_ops(ops: &[Op]) -> Result<()> {
    for op in ops {
        if op.requires_gc() && op.actor != cairn_domain::Actor::Gc {
            return Err(StoreError::Forbidden(format!(
                "{} may not purge items; only gc can",
                op.actor.as_log_string()
            )));
        }
    }
    Ok(())
}
