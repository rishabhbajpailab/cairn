//! Item mutations that need plugin knowledge (validation, idx/title recompute) plus
//! change notification. Handlers and background jobs go through these, never raw ops.

use crate::error::ApiError;
use crate::ports::ChangeEvent;
use crate::state::AppState;
use axum::http::StatusCode;
use cairn_domain::{Actor, CaptureSource, Id, Item, Op, OpKind, SourceKind};
use serde_json::{Map, Value};

/// Types whose changes can move the Scheduler's next alarm.
const SCHEDULED_TYPES: &[&str] = &["reminder", "task"];

/// Recompute derived fields (title, idx) from the payload.
pub fn recompute(state: &AppState, item: &mut Item) {
    if let Some(t) = state.plugins.derive_title(&item.item_type, &item.payload) {
        item.title = t;
    }
    item.idx = state.plugins.extract_idx(&item.item_type, &item.payload);
}

pub async fn notify_change(state: &AppState, kind: &str, id: Id, item_type: &str) {
    state.hub.publish(&ChangeEvent { kind: kind.into(), id }).await;
    if SCHEDULED_TYPES.contains(&item_type) {
        state.scheduler.rearm().await;
    }
}

/// Shallow-merge `partial` into the payload, validate against the plugin schema, recompute
/// idx/title, and apply as one op. A `null` value removes that key (JSON merge patch, one
/// level deep), so optional fields can be cleared; removing a required one fails validation.
pub async fn patch_payload(
    state: &AppState,
    actor: Actor,
    id: Id,
    partial: Map<String, Value>,
) -> Result<Item, ApiError> {
    let current = state.store.get_item(id).await?.ok_or_else(|| ApiError::not_found(id))?;
    let mut next = current.clone();
    let mut set = Map::new();
    let mut unset = Vec::new();
    for (k, v) in partial {
        if v.is_null() {
            if next.payload.remove(&k).is_some() {
                unset.push(k);
            }
        } else {
            next.payload.insert(k.clone(), v.clone());
            set.insert(k, v);
        }
    }
    state
        .plugins
        .validate(&next.item_type, &next.payload)
        .map_err(|errs| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_payload", errs.join("; ")))?;
    recompute(state, &mut next);
    // Index fields that no longer have a value go too (idx is merged, not replaced).
    for k in current.idx.keys() {
        if !next.idx.contains_key(k) && !unset.contains(k) {
            unset.push(k.clone());
        }
    }
    let title = (next.title != current.title).then(|| next.title.clone());
    state
        .store
        .apply(vec![Op::new(
            actor,
            OpKind::ItemPatch {
                id,
                title,
                payload: Some(set),
                tags: None,
                pinned: None,
                idx: Some(next.idx.clone()),
                unset,
            },
        )])
        .await?;
    notify_change(state, "item.patched", id, &next.item_type).await;
    Ok(next)
}

/// Types the UI may not create directly: task runs come only from the scheduler, and task
/// definitions need the DAG lint on save (M5).
pub const NOT_USER_CREATABLE: &[&str] = &["task", "task-run"];

/// Create an item of a known type from a full payload (the web UI's "New" form). Validated
/// and indexed like every other write (invariant 2).
pub async fn create_item(
    state: &AppState,
    actor: Actor,
    item_type: &str,
    payload: Map<String, Value>,
    tags: Vec<String>,
) -> Result<Item, ApiError> {
    if NOT_USER_CREATABLE.contains(&item_type) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_creatable",
            format!("{item_type} items can't be created by hand"),
        ));
    }
    let plugin = state.plugins.get_type(item_type).ok_or_else(|| {
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "unknown_type", format!("unknown type {item_type}"))
    })?;
    state
        .plugins
        .validate(item_type, &payload)
        .map_err(|errs| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_payload", errs.join("; ")))?;
    let mut item = Item::new(item_type, plugin.manifest.version, CaptureSource::new(SourceKind::Ui));
    item.payload = payload;
    for t in tags.iter().map(|t| cairn_domain::normalize_tag(t)) {
        if !t.is_empty() && !item.tags.contains(&t) {
            item.tags.push(t);
        }
    }
    recompute(state, &mut item);
    state.store.apply(vec![Op::new(actor, OpKind::ItemCreate { item: item.clone() })]).await?;
    notify_change(state, "item.created", item.id, &item.item_type).await;
    Ok(item)
}
