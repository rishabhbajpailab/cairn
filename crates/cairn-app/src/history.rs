//! Undo and redo from the ops log (docs/data-model.md § Undo and redo).
//!
//! Every op is logged with `before`, the state it replaced. Undoing a batch applies the
//! inverse of each of its ops, newest first, as a new batch tagged `reverts: undo:<batch>`.
//! Redo undoes that undo batch, tagged `redo:<undo batch>`. Nothing is ever rewritten: the
//! log stays append-only, and the undo and redo stacks are worked out from it each time.
//!
//! Only the user's own batches (`Actor::User`) are on the stacks. Captures, reminders firing,
//! task runs and GC are not, so undo never reverts something the user didn't do here.
//!
//! Inverses:
//! - item create → move to trash (only GC deletes, invariant 10)
//! - item patch → patch back the fields it touched, from `before`
//! - item lifecycle → back to the old lifecycle
//! - edge create ↔ edge delete
//! - view create ↔ view delete; view update → old name, query and config
//! - view layout → the item's old entry (or none)
//! - item purge → never (GC only; its history is redacted)
//!
//! An inverse restores a state the core already accepted, so it's applied as is rather than
//! through `patch_payload`'s validation (invariant 2 still holds: it goes through `apply`).

use crate::auth::Scope;
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use cairn_domain::{Actor, Edge, Id, Item, Lifecycle, Op, OpKind, View};
use cairn_store::{BatchMeta, LoggedOp};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// How many of the user's newest ops-log rows the stacks are worked out from.
pub const WINDOW: u32 = 600;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/history", get(history))
        .route("/api/v1/undo", post(undo))
        .route("/api/v1/redo", post(redo))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reverts {
    Undo(Id),
    Redo(Id),
}

impl Reverts {
    pub fn parse(s: &str) -> Option<Self> {
        let (kind, id) = s.split_once(':')?;
        let id = id.parse().ok()?;
        match kind {
            "undo" => Some(Self::Undo(id)),
            "redo" => Some(Self::Redo(id)),
            _ => None,
        }
    }

    pub fn tag(&self) -> String {
        match self {
            Self::Undo(id) => format!("undo:{id}"),
            Self::Redo(id) => format!("redo:{id}"),
        }
    }
}

/// One logged batch, ops in the order they were applied.
#[derive(Debug, Clone)]
pub struct Batch {
    pub id: Id,
    pub at: DateTime<Utc>,
    pub ops: Vec<LoggedOp>,
    pub reverts: Option<Reverts>,
}

impl Batch {
    /// Short description for the UI: "Edited an item", "Moved 3 cards", …
    pub fn summary(&self) -> String {
        let kinds: BTreeSet<&str> = self.ops.iter().map(|o| o.kind.as_str()).collect();
        let n = self.ops.len();
        let one = |s: &str, many: &str| if n == 1 { s.to_string() } else { format!("{many} ({n})") };
        match kinds.iter().copied().collect::<Vec<_>>().as_slice() {
            ["item.create"] => one("Created an item", "Created items"),
            ["item.patch"] => one("Edited an item", "Edited items"),
            ["item.lifecycle"] => {
                let to =
                    self.ops.first().and_then(|o| o.after.as_ref()).and_then(|a| a.get("to")).and_then(Value::as_str);
                match to {
                    Some("trashed") => one("Moved an item to trash", "Moved items to trash"),
                    Some("archived") => one("Archived an item", "Archived items"),
                    _ => one("Restored an item", "Restored items"),
                }
            }
            ["edge.create"] => one("Linked two items", "Added links"),
            ["edge.delete"] => one("Removed a link", "Removed links"),
            ["edge.create", "edge.delete"] => "Moved an item between buckets".into(),
            ["view.patch"] => one("Moved a card", "Moved cards"),
            ["view.create"] => "Created a view".into(),
            ["view.update"] => "Changed a view".into(),
            ["view.delete"] => "Deleted a view".into(),
            _ => format!("{n} changes"),
        }
    }
}

/// Group rows, newest first as [`cairn_store::Store::recent_ops`] returns them, into batches,
/// oldest first. The log's order is the truth (two batches can share a millisecond, so their
/// ULIDs needn't sort). When `truncated`, the oldest batch may be missing rows and is dropped.
pub fn batches(mut rows: Vec<LoggedOp>, truncated: bool) -> Vec<Batch> {
    rows.reverse();
    let mut out: Vec<Batch> = Vec::new();
    let mut at: std::collections::HashMap<Id, usize> = std::collections::HashMap::new();
    for r in rows {
        match at.get(&r.batch) {
            Some(&i) => out[i].ops.push(r),
            None => {
                at.insert(r.batch, out.len());
                out.push(Batch {
                    id: r.batch,
                    at: r.at,
                    reverts: r.reverts.as_deref().and_then(Reverts::parse),
                    ops: vec![r],
                });
            }
        }
    }
    if truncated && !out.is_empty() {
        out.remove(0);
    }
    out
}

/// Undo and redo stacks (top last), worked out from the batches, oldest first.
/// - an ordinary batch is pushed on the undo stack and clears the redo stack
/// - `undo:X` takes X off the undo stack and pushes the undo batch on the redo stack
/// - `redo:U` takes U off the redo stack and pushes the redo batch on the undo stack
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stacks {
    pub undo: Vec<Id>,
    pub redo: Vec<Id>,
}

pub fn stacks(batches: &[Batch]) -> Stacks {
    let mut s = Stacks::default();
    for b in batches {
        match &b.reverts {
            None => {
                if b.ops.iter().all(|o| o.kind == "item.purge") {
                    continue;
                }
                s.undo.push(b.id);
                s.redo.clear();
            }
            Some(Reverts::Undo(x)) => {
                s.undo.retain(|i| i != x);
                s.redo.push(b.id);
            }
            Some(Reverts::Redo(u)) => {
                s.redo.retain(|i| i != u);
                s.undo.push(b.id);
            }
        }
    }
    s
}

/// Why a batch can't be inverted.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum InverseError {
    #[error("this change was made before Cairn kept undo history (1.1.0)")]
    NoHistory,
    #[error("deleting for good can't be undone")]
    Purge,
    #[error("the ops log row is unreadable: {0}")]
    Corrupt(String),
}

fn parse<T: serde::de::DeserializeOwned>(v: &Option<Value>) -> Result<T, InverseError> {
    let v = v.as_ref().ok_or(InverseError::NoHistory)?;
    serde_json::from_value(v.clone()).map_err(|e| InverseError::Corrupt(e.to_string()))
}

/// The ops that undo `batch`, newest first.
pub fn inverse(batch: &Batch) -> Result<Vec<OpKind>, InverseError> {
    batch.ops.iter().rev().map(inverse_op).collect()
}

fn inverse_op(row: &LoggedOp) -> Result<OpKind, InverseError> {
    if row.kind == "item.purge" {
        return Err(InverseError::Purge);
    }
    let op: OpKind = parse(&row.after)?;
    Ok(match op {
        OpKind::ItemCreate { item } => OpKind::ItemLifecycle { id: item.id, to: Lifecycle::Trashed },
        OpKind::ItemPatch { id, title, payload, tags, pinned, idx, unset, type_version } => {
            let before: Item = parse(&row.before)?;
            let touched: BTreeSet<String> =
                payload.iter().flat_map(|p| p.keys().cloned()).chain(unset.iter().cloned()).collect();
            let mut restore = Map::new();
            for k in &touched {
                if let Some(v) = before.payload.get(k) {
                    restore.insert(k.clone(), v.clone());
                }
            }
            let idx_keys: BTreeSet<String> =
                idx.iter().flat_map(|i| i.keys().cloned()).chain(unset.iter().cloned()).collect();
            // `unset` drops a key from payload and idx together, so only keys absent from both.
            let gone: Vec<String> = touched
                .iter()
                .chain(idx_keys.iter())
                .filter(|k| !before.payload.contains_key(*k) && !before.idx.contains_key(*k))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let idx_back = (!idx_keys.is_empty())
                .then(|| idx_keys.iter().filter_map(|k| before.idx.get(k).map(|v| (k.clone(), v.clone()))).collect());
            OpKind::ItemPatch {
                id,
                title: title.map(|_| before.title.clone()),
                payload: (!touched.is_empty()).then_some(restore),
                tags: tags.map(|_| before.tags.clone()),
                pinned: pinned.map(|_| before.pinned),
                idx: idx_back,
                unset: gone,
                type_version: type_version.map(|_| before.type_version),
            }
        }
        OpKind::ItemLifecycle { id, .. } => {
            let before: Item = parse(&row.before)?;
            OpKind::ItemLifecycle { id, to: before.lifecycle }
        }
        OpKind::ItemPurge { .. } => return Err(InverseError::Purge),
        OpKind::EdgeCreate { edge } => OpKind::EdgeDelete { id: edge.id },
        OpKind::EdgeDelete { .. } => OpKind::EdgeCreate { edge: parse::<Edge>(&row.before)? },
        OpKind::ViewCreate { view } => OpKind::ViewDelete { id: view.id },
        OpKind::ViewDelete { .. } => OpKind::ViewCreate { view: parse::<View>(&row.before)? },
        OpKind::ViewUpdate { id, name, query, config } => {
            let before: View = parse(&row.before)?;
            OpKind::ViewUpdate {
                id,
                name: name.map(|_| before.name.clone()),
                query: query.map(|_| before.query.clone()),
                config: config.map(|_| before.config.clone()),
            }
        }
        OpKind::ViewLayout { id, item, .. } => {
            let before = row.before.as_ref().ok_or(InverseError::NoHistory)?;
            let entry = match before.get("entry") {
                Some(e) if !e.is_null() => {
                    Some(serde_json::from_value(e.clone()).map_err(|e| InverseError::Corrupt(e.to_string()))?)
                }
                _ => None,
            };
            OpKind::ViewLayout { id, item, entry }
        }
    })
}

#[derive(Debug, Serialize)]
pub struct StackTop {
    pub batch: Id,
    pub summary: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct HistoryState {
    pub undo: Option<StackTop>,
    pub redo: Option<StackTop>,
}

async fn load(st: &AppState) -> Result<(Vec<Batch>, Stacks), ApiError> {
    let rows = st.store.recent_ops(&Actor::User.as_log_string(), WINDOW).await?;
    let truncated = rows.len() >= WINDOW as usize;
    let bs = batches(rows, truncated);
    let s = stacks(&bs);
    Ok((bs, s))
}

fn top(bs: &[Batch], id: Option<&Id>, describe: impl Fn(&Batch) -> String) -> Option<StackTop> {
    let id = id?;
    let b = bs.iter().find(|b| b.id == *id)?;
    Some(StackTop { batch: b.id, summary: describe(b), at: b.at })
}

/// What undo and redo would do now.
pub async fn state(st: &AppState) -> Result<HistoryState, ApiError> {
    let (bs, s) = load(st).await?;
    Ok(HistoryState {
        undo: top(&bs, s.undo.last(), describe),
        redo: top(&bs, s.redo.last(), |u| redo_summary(&bs, u)),
    })
}

/// An undo batch of a redo shows as what the user did, not as "undo of undo".
fn describe(b: &Batch) -> String {
    b.summary()
}

fn redo_summary(bs: &[Batch], undo_batch: &Batch) -> String {
    match &undo_batch.reverts {
        Some(Reverts::Undo(x)) => {
            bs.iter().find(|b| b.id == *x).map(Batch::summary).unwrap_or_else(|| undo_batch.summary())
        }
        _ => undo_batch.summary(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

/// Undo or redo the top of the stack. `expect`, when given, must be that batch, so two tabs
/// can't undo the same thing twice (409 otherwise).
pub async fn step(st: &AppState, dir: Direction, expect: Option<Id>) -> Result<Value, ApiError> {
    let (bs, s) = load(st).await?;
    let stack = if dir == Direction::Undo { &s.undo } else { &s.redo };
    let Some(id) = stack.last() else {
        let what = if dir == Direction::Undo { "nothing_to_undo" } else { "nothing_to_redo" };
        return Err(ApiError::new(StatusCode::CONFLICT, what, what.replace('_', " ")));
    };
    if expect.is_some_and(|e| e != *id) {
        return Err(ApiError::new(StatusCode::CONFLICT, "history_moved", "something else changed first; try again"));
    }
    let b = bs.iter().find(|b| b.id == *id).ok_or_else(|| ApiError::not_found(id))?;
    let ops = inverse(b).map_err(|e| ApiError::new(StatusCode::CONFLICT, "cannot_undo", e))?;
    let tag = if dir == Direction::Undo { Reverts::Undo(b.id) } else { Reverts::Redo(b.id) };
    let summary = if dir == Direction::Undo { b.summary() } else { redo_summary(&bs, b) };
    let targets: BTreeSet<String> = b.ops.iter().map(|o| o.target.clone()).collect();
    let ops: Vec<Op> = ops.into_iter().map(|k| Op::new(Actor::User, k)).collect();
    let applied = st.store.apply_with(ops, BatchMeta { reverts: Some(tag.tag()) }).await.map_err(|e| {
        let mut err = ApiError::from(e);
        if err.status == StatusCode::NOT_FOUND || err.status == StatusCode::CONFLICT {
            err = ApiError::new(StatusCode::CONFLICT, "cannot_undo", format!("it has changed since: {}", err.message));
        }
        err
    })?;
    for t in &targets {
        if let Some((_, id)) = t.split_once(':')
            && let Ok(id) = id.parse()
        {
            st.hub.publish(&crate::ports::ChangeEvent { kind: "history.reverted".into(), id }).await;
        }
    }
    st.scheduler.rearm().await; // a reminder may have changed
    Ok(json!({ "batch": applied.batch, "reverted": b.id, "summary": summary }))
}

async fn history(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<HistoryState>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    Ok(Json(state(&st).await?))
}

#[derive(Deserialize, Default)]
struct StepBody {
    batch: Option<Id>,
}

async fn undo(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<StepBody>>,
) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    Ok(Json(step(&st, Direction::Undo, body.unwrap_or_default().0.batch).await?))
}

async fn redo(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<StepBody>>,
) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    Ok(Json(step(&st, Direction::Redo, body.unwrap_or_default().0.batch).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::router;
    use crate::testing::{call, harness};
    use axum::body::Body;
    use axum::http::Request;

    fn req(method: &str, path: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer ui")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn new_todo(app: &Router, text: &str) -> Id {
        let (s, b) =
            call(app.clone(), req("POST", "/api/v1/items", json!({ "type": "todo", "payload": { "text": text } })))
                .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        b["id"].as_str().unwrap().parse().unwrap()
    }

    async fn get(app: &Router, id: Id) -> Value {
        call(app.clone(), req("GET", &format!("/api/v1/items/{id}"), Value::Null)).await.1
    }

    #[tokio::test]
    async fn undo_and_redo_a_payload_edit_a_clear_and_tags() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let id = new_todo(&app, "Renew passport").await;
        let path = format!("/api/v1/items/{id}");
        let (s, _) = call(
            app.clone(),
            req("PATCH", &path, json!({ "payload": { "due": "2027-01-02T09:00:00Z", "priority": 3 } })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        call(
            app.clone(),
            req(
                "PATCH",
                &path,
                json!({ "payload": { "text": "Renew passport today", "priority": null }, "tags": ["Admin"] }),
            ),
        )
        .await;
        let edited = get(&app, id).await;
        assert_eq!(edited["title"], "Renew passport today");
        assert!(edited["payload"].get("priority").is_none());

        let (_, hist) = call(app.clone(), req("GET", "/api/v1/history", Value::Null)).await;
        assert_eq!(hist["undo"]["summary"], "Edited an item");
        assert!(hist["redo"].is_null());

        // The second PATCH was two batches (payload, then tags): two undo steps.
        let (s, b) = call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        assert_eq!(s, StatusCode::OK, "{b}");
        assert_eq!(get(&app, id).await["tags"], json!([]), "tags first");
        let (s, _) = call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        assert_eq!(s, StatusCode::OK);
        let back = get(&app, id).await;
        assert_eq!(back["title"], "Renew passport");
        assert_eq!(back["payload"]["priority"], 3, "cleared field is back");
        assert_eq!(back["idx"]["priority"], 3);
        assert!(back["payload"]["due"].is_string());

        // The first PATCH added `due` and `priority`: undoing it removes both again.
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        let first = get(&app, id).await;
        assert!(first["payload"].get("due").is_none() && first["idx"].get("due").is_none(), "{first}");
        call(app.clone(), req("POST", "/api/v1/redo", json!({}))).await;
        call(app.clone(), req("POST", "/api/v1/redo", json!({}))).await;
        assert_eq!(get(&app, id).await["title"], "Renew passport today");
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;

        // Redo walks forward again.
        let (_, hist) = call(app.clone(), req("GET", "/api/v1/history", Value::Null)).await;
        assert_eq!(hist["redo"]["summary"], "Edited an item");
        call(app.clone(), req("POST", "/api/v1/redo", json!({}))).await;
        let again = get(&app, id).await;
        assert_eq!(again["title"], "Renew passport today");
        assert!(again["payload"].get("priority").is_none() && again["idx"].get("priority").is_none());

        // A new change clears the redo stack.
        call(app.clone(), req("POST", &format!("{path}/lifecycle"), json!({ "to": "archived" }))).await;
        let (_, hist) = call(app.clone(), req("GET", "/api/v1/history", Value::Null)).await;
        assert!(hist["redo"].is_null(), "{hist}");
        assert_eq!(hist["undo"]["summary"], "Archived an item");
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        assert_eq!(get(&app, id).await["lifecycle"], "active");
    }

    #[tokio::test]
    async fn undo_create_trashes_and_links_round_trip() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let a = new_todo(&app, "A").await;
        let b = new_todo(&app, "B").await;
        let (_, edge) =
            call(app.clone(), req("POST", "/api/v1/edges", json!({ "from": a, "to": b, "kind": "blocks" }))).await;
        let eid = edge["id"].as_str().unwrap();
        call(app.clone(), req("DELETE", &format!("/api/v1/edges/{eid}"), Value::Null)).await;
        assert!(h.state.store.edges_of(a).await.unwrap().is_empty());

        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await; // the delete
        let edges = h.state.store.edges_of(a).await.unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].id.to_string(), eid, "same edge back");
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await; // the create
        assert!(h.state.store.edges_of(a).await.unwrap().is_empty());
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await; // item B
        assert_eq!(get(&app, b).await["lifecycle"], "trashed", "undoing a create moves to trash");
        assert!(!h.hub.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn expect_guards_against_double_undo_and_empty_stacks_say_so() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let (s, b) = call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("nothing_to_undo")));
        new_todo(&app, "A").await;
        let (s, b) = call(app.clone(), req("POST", "/api/v1/undo", json!({ "batch": Id::new() }))).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("history_moved")));
        let (s, b) = call(app.clone(), req("POST", "/api/v1/redo", json!({}))).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("nothing_to_redo")));
        // Capture-only tokens can't undo.
        let r = Request::post("/api/v1/undo").header("authorization", "Bearer cap").body(Body::empty()).unwrap();
        assert_eq!(call(app.clone(), r).await.0, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn only_the_users_batches_are_undoable() {
        let h = harness();
        let mut item = Item::new("todo", 1, cairn_domain::CaptureSource::new(cairn_domain::SourceKind::Ui));
        item.payload.insert("text".into(), json!("from the phone"));
        h.state.store.apply(vec![Op::new(Actor::Ingest("api".into()), OpKind::ItemCreate { item })]).await.unwrap();
        let st = state(&h.state).await.unwrap();
        assert!(st.undo.is_none());
    }

    fn row(batch: Id, kind: &str, reverts: Option<Reverts>) -> LoggedOp {
        LoggedOp {
            batch,
            at: Utc::now(),
            actor: "user".into(),
            kind: kind.into(),
            target: "item:x".into(),
            before: None,
            after: None,
            reverts: reverts.map(|r| r.tag()),
        }
    }

    #[test]
    fn stacks_follow_undo_and_redo() {
        let mut ids: Vec<Id> = (0..5).map(|_| Id::new()).collect();
        ids.sort();
        let (a, b, ub, rb, c) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
        // a, b, undo b, redo (undo of undo-b), then a new change c.
        let rows = vec![
            row(a, "item.patch", None),
            row(b, "item.patch", None),
            row(ub, "item.patch", Some(Reverts::Undo(b))),
            row(rb, "item.patch", Some(Reverts::Redo(ub))),
        ];
        let bs = batches(rows.clone().into_iter().rev().collect(), false);
        assert_eq!(stacks(&bs), Stacks { undo: vec![a, rb], redo: vec![] });
        let bs = batches(rows[..3].iter().cloned().rev().collect(), false);
        assert_eq!(stacks(&bs), Stacks { undo: vec![a], redo: vec![ub] });
        let mut more = rows[..3].to_vec();
        more.push(row(c, "item.patch", None));
        let bs = batches(more.into_iter().rev().collect(), false);
        assert_eq!(stacks(&bs), Stacks { undo: vec![a, c], redo: vec![] });
    }

    #[test]
    fn rows_without_history_and_purges_cannot_be_inverted() {
        let mut r = row(Id::new(), "item.lifecycle", None);
        r.after = Some(json!({ "kind": "item_lifecycle", "id": Id::new(), "to": "archived" }));
        let b = Batch { id: r.batch, at: r.at, reverts: None, ops: vec![r] };
        assert_eq!(inverse(&b), Err(InverseError::NoHistory));
        let p = row(Id::new(), "item.purge", None);
        let b = Batch { id: p.batch, at: p.at, reverts: None, ops: vec![p] };
        assert_eq!(inverse(&b), Err(InverseError::Purge));
    }
}
