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
use cairn_domain::{Capture, Edge, Id, Item, Op, OpKind, Query, View};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

/// Extra facts logged with a batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchMeta {
    /// Set on a batch that undoes or redoes another: `undo:<batch>` or `redo:<batch>`.
    pub reverts: Option<String>,
}

/// One row of the ops log, as read back for undo/redo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggedOp {
    pub batch: Id,
    pub at: DateTime<Utc>,
    pub actor: String,
    /// `item.patch`, `edge.create`, …
    pub kind: String,
    /// `item:<id>`, `link:<id>`, `view:<id>`.
    pub target: String,
    /// What the target looked like before the op, for ops that change or remove something
    /// (see [`before_needed`]). Missing on rows written before 1.1.0 and on redacted rows.
    #[serde(default)]
    pub before: Option<Value>,
    /// The op itself (`OpKind` as JSON). Missing on purges and redacted rows.
    #[serde(default)]
    pub after: Option<Value>,
    #[serde(default)]
    pub reverts: Option<String>,
}

/// What a store snapshots into `before` for an op, so the op can be inverted later:
/// - item patch, item lifecycle: the whole item
/// - edge delete: the edge
/// - view update, view delete: the view
/// - view layout: `{ "entry": <the item's old entry> }`, or `{}` if it had none
/// - anything else: nothing (creations are inverted from the op alone; purges never are)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeforeNeeded {
    Item(Id),
    Edge(Id),
    View(Id),
    LayoutEntry { view: Id, item: Id },
}

pub fn before_needed(kind: &OpKind) -> Option<BeforeNeeded> {
    match kind {
        OpKind::ItemPatch { id, .. } | OpKind::ItemLifecycle { id, .. } => Some(BeforeNeeded::Item(*id)),
        OpKind::EdgeDelete { id } => Some(BeforeNeeded::Edge(*id)),
        OpKind::ViewUpdate { id, .. } | OpKind::ViewDelete { id } => Some(BeforeNeeded::View(*id)),
        OpKind::ViewLayout { id, item, .. } => Some(BeforeNeeded::LayoutEntry { view: *id, item: *item }),
        OpKind::ItemCreate { .. }
        | OpKind::ItemPurge { .. }
        | OpKind::EdgeCreate { .. }
        | OpKind::ViewCreate { .. } => None,
    }
}

/// Ops-log `target` for an op.
pub fn op_target(kind: &OpKind) -> String {
    match kind {
        OpKind::ItemCreate { item } => format!("item:{}", item.id),
        OpKind::ItemPatch { id, .. } | OpKind::ItemLifecycle { id, .. } | OpKind::ItemPurge { id } => {
            format!("item:{id}")
        }
        OpKind::EdgeCreate { edge } => format!("link:{}", edge.id),
        OpKind::EdgeDelete { id } => format!("link:{id}"),
        OpKind::ViewCreate { view } => format!("view:{}", view.id),
        OpKind::ViewUpdate { id, .. } | OpKind::ViewDelete { id } | OpKind::ViewLayout { id, .. } => {
            format!("view:{id}")
        }
    }
}

/// Ops-log `kind` for an op (docs/data-model.md § Op).
pub fn op_kind_name(kind: &OpKind) -> &'static str {
    match kind {
        OpKind::ItemCreate { .. } => "item.create",
        OpKind::ItemPatch { .. } => "item.patch",
        OpKind::ItemLifecycle { .. } => "item.lifecycle",
        OpKind::ItemPurge { .. } => "item.purge",
        OpKind::EdgeCreate { .. } => "edge.create",
        OpKind::EdgeDelete { .. } => "edge.delete",
        OpKind::ViewCreate { .. } => "view.create",
        OpKind::ViewUpdate { .. } => "view.update",
        OpKind::ViewDelete { .. } => "view.delete",
        OpKind::ViewLayout { .. } => "view.patch",
    }
}

#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// Apply ops atomically and append them to the ops log, each with a `before` snapshot
    /// (see [`before_needed`]). Rejects `ItemPurge` unless the actor is `Actor::Gc`.
    async fn apply(&self, ops: Vec<Op>) -> Result<Applied> {
        self.apply_with(ops, BatchMeta::default()).await
    }

    /// [`Store::apply`] with extra facts for the ops log (undo/redo batches).
    async fn apply_with(&self, ops: Vec<Op>, meta: BatchMeta) -> Result<Applied>;

    /// The newest ops-log rows written by `actor` (e.g. `user`), newest first, at most `limit`.
    async fn recent_ops(&self, actor: &str, limit: u32) -> Result<Vec<LoggedOp>>;

    /// Every view, oldest first.
    async fn list_views(&self) -> Result<Vec<View>>;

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
