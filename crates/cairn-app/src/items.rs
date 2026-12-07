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
    // An item on an older plugin version is migrated first, in the same op.
    let migrated = match migration_patch(state, &current) {
        Some(Ok(OpKind::ItemPatch { payload: Some(p), type_version, .. })) => Some((p, type_version)),
        _ => None,
    };
    let mut next = current.clone();
    let mut set = Map::new();
    let mut unset = Vec::new();
    let mut type_version = None;
    if let Some((p, v)) = migrated {
        for k in current.payload.keys().filter(|k| !p.contains_key(*k)) {
            unset.push(k.clone());
        }
        set = p.clone();
        next.payload = p;
        type_version = v;
        next.type_version = v.unwrap_or(next.type_version);
    }
    for (k, v) in partial {
        if v.is_null() {
            set.remove(&k);
            if next.payload.remove(&k).is_some() && !unset.contains(&k) {
                unset.push(k);
            }
        } else {
            next.payload.insert(k.clone(), v.clone());
            unset.retain(|u| *u != k);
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
                type_version,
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

/// Run one of the item's plugin-declared actions (`actions` in plugin.json): a payload
/// patch, a snooze (`snoozed_until` = now + span), a lifecycle change, or several of these.
/// The web app's renderers call this through `ctx.action(name)`.
pub async fn run_action(state: &AppState, actor: Actor, id: Id, name: &str) -> Result<Item, ApiError> {
    let item = state.store.get_item(id).await?.ok_or_else(|| ApiError::not_found(id))?;
    let spec = state.plugins.get_type(&item.item_type).and_then(|t| t.manifest.actions.get(name)).cloned().ok_or_else(
        || ApiError::new(StatusCode::NOT_FOUND, "unknown_action", format!("{} has no action `{name}`", item.item_type)),
    )?;
    let mut partial = spec.patch.clone().unwrap_or_default();
    if let Some(span) = &spec.snooze {
        let at = cairn_domain::reltime::resolve(span, chrono::Utc::now())
            .map_err(|e| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_action", e.to_string()))?;
        partial.insert("snoozed_until".into(), Value::String(cairn_domain::reltime::canonical(at)));
    }
    if !partial.is_empty() {
        patch_payload(state, actor.clone(), id, partial).await?;
    }
    if let Some(to) = &spec.lifecycle {
        let to = match to.as_str() {
            "archive" | "archived" => cairn_domain::Lifecycle::Archived,
            "trash" | "trashed" => cairn_domain::Lifecycle::Trashed,
            _ => cairn_domain::Lifecycle::Active,
        };
        state.store.apply(vec![Op::new(actor, OpKind::ItemLifecycle { id, to })]).await?;
        notify_change(state, "item.lifecycle", id, &item.item_type).await;
    }
    state.store.get_item(id).await?.ok_or_else(|| ApiError::not_found(id))
}

/// Result of [`migrate_type`].
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct MigrateReport {
    #[serde(rename = "type")]
    pub item_type: String,
    /// The plugin's current version.
    pub version: u32,
    pub dry_run: bool,
    /// Items found on an older version.
    pub outdated: usize,
    /// Items moved to `version` (or, on a dry run, that would be).
    pub migrated: usize,
    /// Items left alone, with why: the migrated payload fails the schema, or a migration
    /// step is missing.
    pub failed: Vec<MigrateFailure>,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct MigrateFailure {
    pub id: Id,
    pub from: u32,
    pub reason: String,
}

/// Items per batch when migrating in bulk.
const MIGRATE_BATCH: usize = 100;
/// Items one call looks at. Call again for the rest (the report says how many were outdated).
pub const MIGRATE_MAX: u32 = 2000;

/// The patch that moves `current` to the plugin's version, or why it can't.
fn migration_patch(state: &AppState, current: &Item) -> Option<Result<OpKind, String>> {
    let target = state.plugins.get_type(&current.item_type)?.manifest.version;
    let (payload, version) =
        state.plugins.migrate_payload(&current.item_type, &current.payload, current.type_version)?;
    if version < target {
        return Some(Err(format!("no migration from version {version} (plugin is at {target})")));
    }
    if let Err(errs) = state.plugins.validate(&current.item_type, &payload) {
        return Some(Err(errs.join("; ")));
    }
    let mut next = current.clone();
    next.payload = payload;
    recompute(state, &mut next);
    let mut unset: Vec<String> = current.payload.keys().filter(|k| !next.payload.contains_key(*k)).cloned().collect();
    for k in current.idx.keys() {
        if !next.idx.contains_key(k) && !unset.contains(k) {
            unset.push(k.clone());
        }
    }
    Some(Ok(OpKind::ItemPatch {
        id: current.id,
        title: (next.title != current.title).then(|| next.title.clone()),
        payload: Some(next.payload.clone()),
        tags: None,
        pinned: None,
        idx: Some(next.idx.clone()),
        unset,
        type_version: Some(version),
    }))
}

/// Bring every item of `item_type` on an older plugin version up to date with the plugin's
/// declarative migrations (`migrations.json`, docs/plugins.md § Migrations). Items whose
/// migrated payload doesn't validate are reported and left alone. Runs as `actor` (the user,
/// from the admin endpoint), so a migration batch shows up in undo.
pub async fn migrate_type(
    state: &AppState,
    actor: Actor,
    item_type: &str,
    dry_run: bool,
) -> Result<MigrateReport, ApiError> {
    let plugin = state.plugins.get_type(item_type).ok_or_else(|| {
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "unknown_type", format!("unknown type {item_type}"))
    })?;
    let version = plugin.manifest.version;
    let q = cairn_domain::Query {
        types: vec![item_type.into()],
        lifecycle: vec![
            cairn_domain::Lifecycle::Active,
            cairn_domain::Lifecycle::Archived,
            cairn_domain::Lifecycle::Trashed,
        ],
        filters: vec![cairn_domain::Where {
            field: "type_version".into(),
            op: cairn_domain::Cmp::Lt,
            value: serde_json::json!(version),
        }],
        limit: Some(MIGRATE_MAX),
        ..Default::default()
    };
    let items = state.store.query_items(&q, chrono::Utc::now()).await?;
    let mut report = MigrateReport {
        item_type: item_type.into(),
        version,
        dry_run,
        outdated: items.len(),
        migrated: 0,
        failed: vec![],
    };
    let mut ops = Vec::new();
    for it in &items {
        match migration_patch(state, it) {
            None => {}
            Some(Err(reason)) => report.failed.push(MigrateFailure { id: it.id, from: it.type_version, reason }),
            Some(Ok(op)) => ops.push(Op::new(actor.clone(), op)),
        }
    }
    report.migrated = ops.len();
    if !dry_run {
        for chunk in ops.chunks(MIGRATE_BATCH) {
            state.store.apply(chunk.to_vec()).await?;
        }
        if report.migrated > 0 {
            for it in items.iter().take(1) {
                notify_change(state, "item.migrated", it.id, item_type).await;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::harness;
    use cairn_plugins::migrate::Migration;
    use serde_json::json;
    use std::sync::Arc;

    /// The real `todo` plugin, pretend-bumped to version 2: `notes` became `details`.
    fn todo_v2(h: &mut crate::testing::Harness) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let reg = cairn_plugins::Registry::load(&root).unwrap();
        let t = reg.get_type("todo").unwrap();
        let mut manifest = t.manifest.clone();
        manifest.version = 2;
        let mut schema: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("types/todo/schema.json")).unwrap()).unwrap();
        schema["properties"]["details"] = json!({ "type": "string" });
        schema["properties"].as_object_mut().unwrap().remove("notes");
        let mut fresh = cairn_plugins::Registry::default();
        for name in reg.type_names().map(String::from).collect::<Vec<_>>() {
            if name != "todo" {
                let lt = reg.get_type(&name).unwrap();
                let s: Value = serde_json::from_str(
                    &std::fs::read_to_string(root.join(&lt.dir).join(&lt.manifest.schema)).unwrap(),
                )
                .unwrap();
                fresh.insert_type(lt.manifest.clone(), &s, lt.dir.clone()).unwrap();
            }
        }
        fresh.insert_type(manifest, &schema, "types/todo".into()).unwrap();
        let ms: Vec<Migration> =
            serde_json::from_value(json!([{ "from": 1, "steps": [{ "rename": ["notes", "details"] }] }])).unwrap();
        fresh.set_migrations("todo", ms);
        h.state.plugins = Arc::new(fresh);
    }

    async fn v1_todo(h: &crate::testing::Harness, payload: Value) -> Item {
        let mut it = Item::new("todo", 1, CaptureSource::new(SourceKind::Ui));
        it.payload = payload.as_object().unwrap().clone();
        it.title = it.payload["text"].as_str().unwrap_or("").into();
        h.state.store.apply(vec![Op::new(Actor::User, OpKind::ItemCreate { item: it.clone() })]).await.unwrap();
        it
    }

    #[tokio::test]
    async fn migrate_type_dry_runs_then_migrates_and_reports_failures() {
        let mut h = harness();
        let a = v1_todo(&h, json!({ "text": "A", "notes": "n" })).await;
        let b = v1_todo(&h, json!({ "text": "B" })).await;
        // Valid at v1, but `bogus` isn't allowed by the v2 schema either: reported, left alone.
        let bad = v1_todo(&h, json!({ "text": "C", "bogus": 1 })).await;
        todo_v2(&mut h);

        let dry = migrate_type(&h.state, Actor::User, "todo", true).await.unwrap();
        assert_eq!((dry.outdated, dry.migrated, dry.failed.len()), (3, 2, 1));
        assert_eq!(dry.failed[0].id, bad.id);
        assert_eq!(h.state.store.get_item(a.id).await.unwrap().unwrap().type_version, 1, "dry run writes nothing");

        let done = migrate_type(&h.state, Actor::User, "todo", false).await.unwrap();
        assert_eq!(done.migrated, 2);
        let a2 = h.state.store.get_item(a.id).await.unwrap().unwrap();
        assert_eq!((a2.type_version, a2.payload.get("details")), (2, Some(&json!("n"))));
        assert!(!a2.payload.contains_key("notes"));
        assert_eq!(h.state.store.get_item(b.id).await.unwrap().unwrap().type_version, 2);
        let again = migrate_type(&h.state, Actor::User, "todo", false).await.unwrap();
        assert_eq!((again.outdated, again.migrated), (1, 0), "only the failure is left");

        assert!(migrate_type(&h.state, Actor::User, "nope", true).await.is_err());
    }

    #[tokio::test]
    async fn actions_patch_snooze_and_archive() {
        let h = harness();
        let t = v1_todo(&h, json!({ "text": "A" })).await;
        let done = run_action(&h.state, Actor::User, t.id, "complete").await.unwrap();
        assert_eq!(done.payload["done"], json!(true));
        let later = run_action(&h.state, Actor::User, t.id, "snooze_1d").await.unwrap();
        assert!(later.idx["snoozed_until"].as_str().unwrap() > chrono::Utc::now().to_rfc3339().as_str());
        assert!(run_action(&h.state, Actor::User, t.id, "explode").await.is_err());
        let mut it = Item::new("hold-that-thought", 1, CaptureSource::new(SourceKind::Ui));
        it.payload.insert("text".into(), json!("idea"));
        h.state.store.apply(vec![Op::new(Actor::User, OpKind::ItemCreate { item: it.clone() })]).await.unwrap();
        let archived = run_action(&h.state, Actor::User, it.id, "archive").await.unwrap();
        assert_eq!(archived.lifecycle, cairn_domain::Lifecycle::Archived);
    }

    #[tokio::test]
    async fn editing_an_outdated_item_migrates_it_first() {
        let mut h = harness();
        let a = v1_todo(&h, json!({ "text": "A", "notes": "n" })).await;
        todo_v2(&mut h);
        let mut p = Map::new();
        p.insert("done".into(), json!(true));
        let next = patch_payload(&h.state, Actor::User, a.id, p).await.unwrap();
        assert_eq!(next.type_version, 2);
        let stored = h.state.store.get_item(a.id).await.unwrap().unwrap();
        assert_eq!(stored.type_version, 2);
        assert_eq!(stored.payload.get("details"), Some(&json!("n")));
        assert!(!stored.payload.contains_key("notes"));
        assert_eq!(stored.payload.get("done"), Some(&json!(true)));
    }
}
