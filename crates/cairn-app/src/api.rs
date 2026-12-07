//! REST API. Keep handlers thin: auth → parse → service call → map errors.
//! Mounted by `cairn` (hosts/server), which also serves the web app and plugin views.js.

use crate::auth::Scope;
use crate::error::ApiError;
use crate::ingest;
use crate::items;
use crate::items::{notify_change, patch_payload};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use cairn_domain::{Actor, Edge, EdgeKind, Id, Item, Lifecycle, Op, OpKind, Query};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Routes that machines call (phones, scripts, webhooks, Discord) and that therefore bypass
/// the GitHub sign-in in front of Cairn (ADR 0015, `deploy/sign-in.cfg`). Each one checks a
/// credential of its own. Everything else needs the sign-in as well as a token.
/// `hosts/server/tests/sign_in_routes.rs` fails if `sign-in.cfg` and this list disagree.
pub const MACHINE_ROUTES: &[(&str, &str)] = &[
    ("POST", "/api/v1/capture"),
    ("POST", "/ingest/webhook/{source}"),
    ("POST", "/integrations/discord/interactions"),
    ("GET", "/healthz"),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/capture", post(ingest::capture_handler))
        .route("/ingest/webhook/{source}", post(ingest::webhook_handler))
        .route("/api/v1/items", post(create_item))
        .route("/api/v1/items/{id}", get(get_item).patch(patch_item))
        .route("/api/v1/items/{id}/lifecycle", post(set_lifecycle))
        .route("/api/v1/items/{id}/edges", get(item_edges))
        .route("/api/v1/items/{id}/move", post(move_item))
        .route("/api/v1/items/{id}/actions/{name}", post(run_action))
        .route("/api/v1/query", post(query))
        .route("/api/v1/edges", post(create_edge))
        .route("/api/v1/edges/{id}", delete(delete_edge))
        .route("/api/v1/types", get(list_types))
        .route("/api/v1/tasks/{id}/dry-run", post(dry_run))
        .route("/api/v1/onboarding", post(seed_onboarding))
        .route("/integrations/discord/interactions", post(crate::discord::interactions))
        .route("/api/v1/admin/migrate-type/{type}", post(migrate_type))
        .merge(crate::tokens::routes())
        .merge(crate::views::routes())
        .merge(crate::history::routes())
}

fn parse_id(s: &str) -> Result<Id, ApiError> {
    s.parse().map_err(|_| ApiError::bad_request("invalid id"))
}

async fn get_item(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Item>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    let id = parse_id(&id)?;
    st.store.get_item(id).await?.map(Json).ok_or_else(|| ApiError::not_found(id))
}

#[derive(Deserialize)]
struct CreateBody {
    #[serde(rename = "type")]
    item_type: String,
    payload: Map<String, Value>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Create an item from a full, typed payload (the web UI's "New" form). Captures stay the
/// way in for free text; this is for when the type is already known.
async fn create_item(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> Result<(StatusCode, Json<Item>), ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let item = items::create_item(&st, Actor::User, &body.item_type, body.payload, body.tags).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

/// `payload` is a shallow merge; `null` clears an optional field.
#[derive(Deserialize)]
struct PatchBody {
    title: Option<String>,
    payload: Option<Map<String, Value>>,
    tags: Option<Vec<String>>,
    pinned: Option<bool>,
}

async fn patch_item(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PatchBody>,
) -> Result<Json<Item>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    if let Some(p) = body.payload {
        patch_payload(&st, Actor::User, id, p).await?;
    }
    if body.title.is_some() || body.tags.is_some() || body.pinned.is_some() {
        let tags = body.tags.map(|t| t.iter().map(|s| cairn_domain::normalize_tag(s)).collect());
        st.store
            .apply(vec![Op::new(
                Actor::User,
                OpKind::ItemPatch {
                    id,
                    title: body.title,
                    payload: None,
                    tags,
                    pinned: body.pinned,
                    idx: None,
                    unset: vec![],
                    type_version: None,
                },
            )])
            .await?;
    }
    let item = st.store.get_item(id).await?.ok_or_else(|| ApiError::not_found(id))?;
    notify_change(&st, "item.patched", id, &item.item_type).await;
    Ok(Json(item))
}

#[derive(Deserialize)]
struct LifecycleBody {
    to: Lifecycle,
}

async fn set_lifecycle(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<LifecycleBody>,
) -> Result<StatusCode, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    st.store.apply(vec![Op::new(Actor::User, OpKind::ItemLifecycle { id, to: body.to })]).await?;
    let t = st.store.get_item(id).await?.map(|i| i.item_type).unwrap_or_default();
    notify_change(&st, "item.lifecycle", id, &t).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn item_edges(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Vec<Edge>>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    Ok(Json(st.store.edges_of(parse_id(&id)?).await?))
}

async fn query(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(q): Json<Query>,
) -> Result<Json<Vec<Item>>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    Ok(Json(st.store.query_items(&q, Utc::now()).await?))
}

#[derive(Deserialize)]
struct EdgeBody {
    from: Id,
    to: Id,
    kind: EdgeKind,
    #[serde(default)]
    props: Map<String, Value>,
}

async fn create_edge(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<EdgeBody>,
) -> Result<(StatusCode, Json<Edge>), ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let mut edge = Edge::new(b.from, b.to, b.kind);
    edge.props = b.props;
    st.store.apply(vec![Op::new(Actor::User, OpKind::EdgeCreate { edge: edge.clone() })]).await?;
    notify_change(&st, "edge.created", edge.from, "").await;
    Ok((StatusCode::CREATED, Json(edge)))
}

async fn delete_edge(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    st.store.apply(vec![Op::new(Actor::User, OpKind::EdgeDelete { id })]).await?;
    notify_change(&st, "edge.deleted", id, "").await;
    Ok(StatusCode::NO_CONTENT)
}

async fn run_action(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
) -> Result<Json<Item>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    Ok(Json(items::run_action(&st, Actor::User, parse_id(&id)?, &name).await?))
}

/// Move an item between buckets: drop the `contains` link from `from`, add one from `to`, as
/// one batch (one undo step). Either may be left out: no `from` adds to a bucket, no `to`
/// takes it out.
#[derive(Deserialize)]
struct MoveBody {
    from: Option<Id>,
    to: Option<Id>,
}

async fn move_item(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<MoveBody>,
) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    if b.from == b.to {
        return Ok(Json(json!({ "edge": null })));
    }
    for bucket in [b.from, b.to].into_iter().flatten() {
        let it = st.store.get_item(bucket).await?.ok_or_else(|| ApiError::not_found(bucket))?;
        if it.item_type != "bucket" {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_a_bucket",
                format!("{bucket} is not a bucket"),
            ));
        }
    }
    let existing = st.store.edges_of(id).await?;
    let contains = |from: Id| existing.iter().find(|e| e.from == from && e.to == id && e.kind == EdgeKind::Contains);
    let mut ops = Vec::new();
    if let Some(e) = b.from.and_then(contains) {
        ops.push(Op::new(Actor::User, OpKind::EdgeDelete { id: e.id }));
    }
    let mut created = None;
    if let Some(to) = b.to
        && contains(to).is_none()
    {
        let edge = Edge::new(to, id, EdgeKind::Contains);
        ops.push(Op::new(Actor::User, OpKind::EdgeCreate { edge: edge.clone() }));
        created = Some(edge);
    }
    if !ops.is_empty() {
        st.store.apply(ops).await?;
        notify_change(&st, "edge.moved", id, "").await;
    }
    Ok(Json(json!({ "edge": created })))
}

#[derive(Deserialize)]
struct MigrateParams {
    #[serde(default)]
    dry_run: bool,
}

/// Bulk plugin migration (admin): `POST /api/v1/admin/migrate-type/{type}[?dry_run=true]`.
async fn migrate_type(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(item_type): Path<String>,
    axum::extract::Query(p): axum::extract::Query<MigrateParams>,
) -> Result<Json<items::MigrateReport>, ApiError> {
    st.tokens.check(&headers, Scope::Admin)?;
    Ok(Json(items::migrate_type(&st, Actor::User, &item_type, p.dry_run).await?))
}

async fn list_types(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    let types: Vec<Value> = st
        .plugins
        .type_names()
        .filter_map(|n| st.plugins.get_type(n))
        .map(|t| {
            json!({
                "name": t.manifest.name,
                "version": t.manifest.version,
                "title": t.manifest.title,
                "icon": t.manifest.icon,
                "index": t.manifest.index,
                "actions": t.manifest.actions,
                "views": t.manifest.views.as_ref().map(|v| format!("/plugins/types/{}/{v}", t.manifest.name)),
                // Served next to views.js (web/scripts/copy-plugins.mjs); drives the generic editor.
                "schema": format!("/plugins/types/{}/schema.json", t.manifest.name),
                "creatable": !items::NOT_USER_CREATABLE.contains(&t.manifest.name.as_str()),
                "title_from": t.manifest.title_from,
            })
        })
        .collect();
    Ok(Json(json!({ "types": types })))
}

/// Seed the "Getting started" checklist (`crate::onboarding`). 201 when written, 200 when
/// one already exists.
async fn seed_onboarding(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let r = crate::onboarding::seed(&st).await?;
    let status = if r.created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(json!(r))))
}

async fn dry_run(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    Err(ApiError::not_implemented("task dry-run (M5)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, harness};
    use axum::body::Body;
    use axum::http::Request;

    #[tokio::test]
    async fn moving_between_buckets_is_one_undo_step() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let post = |path: &str, body: Value| {
            Request::post(path)
                .header("authorization", "Bearer ui")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let mut ids = vec![];
        for (t, p) in [
            ("bucket", json!({ "name": "Home" })),
            ("bucket", json!({ "name": "Work" })),
            ("todo", json!({ "text": "Tax" })),
        ] {
            let (_, b) = call(app.clone(), post("/api/v1/items", json!({ "type": t, "payload": p }))).await;
            ids.push(b["id"].as_str().unwrap().parse::<Id>().unwrap());
        }
        let (home, work, tax) = (ids[0], ids[1], ids[2]);
        let mv = |from: Option<Id>, to: Option<Id>| {
            post(&format!("/api/v1/items/{tax}/move"), json!({ "from": from, "to": to }))
        };
        let (s, b) = call(app.clone(), mv(None, Some(home))).await;
        assert_eq!(s, StatusCode::OK, "{b}");
        call(app.clone(), mv(Some(home), Some(work))).await;
        let edges = h.state.store.edges_of(tax).await.unwrap();
        assert_eq!(edges.iter().map(|e| e.from).collect::<Vec<_>>(), vec![work]);
        let (_, hist) = call(
            app.clone(),
            Request::get("/api/v1/history").header("authorization", "Bearer ui").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(hist["undo"]["summary"], "Moved an item between buckets");
        call(app.clone(), post("/api/v1/undo", json!({}))).await;
        let edges = h.state.store.edges_of(tax).await.unwrap();
        assert_eq!(edges.iter().map(|e| e.from).collect::<Vec<_>>(), vec![home], "one step back");
        // Only buckets can hold items.
        let (s, b) = call(app.clone(), post(&format!("/api/v1/items/{home}/move"), json!({ "to": tax }))).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("not_a_bucket")));
    }

    #[tokio::test]
    async fn capture_plans_item_spools_then_consumer_persists() {
        let h = harness();
        let app = router().with_state(h.state.clone());

        let req = Request::post("/api/v1/capture")
            .header("authorization", "Bearer cap")
            .header("content-type", "text/plain")
            .body(Body::from("todo: renew registration"))
            .unwrap();
        let (status, body) = call(app.clone(), req).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(body["type"], "todo");
        let id: Id = body["item_id"].as_str().unwrap().parse().unwrap();
        assert!(h.state.store.get_item(id).await.unwrap().is_none(), "not written until the consumer runs");

        for msg in h.spool.drain() {
            crate::ingest::process_capture(&h.state, &msg).await.unwrap();
            // redelivery is harmless
            crate::ingest::process_capture(&h.state, &msg).await.unwrap();
        }
        let item = h.state.store.get_item(id).await.unwrap().unwrap();
        assert_eq!(item.title, "renew registration");
        assert_eq!(h.hub.0.lock().unwrap().len(), 2, "one change event per delivery");
    }

    #[tokio::test]
    async fn json_capture_falls_back_to_inbox_with_normalized_tags() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let req = Request::post("/api/v1/capture")
            .header("authorization", "Bearer cap")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"text":"what if buckets could nest","tags":["Ideas"]}"#))
            .unwrap();
        let (_, body) = call(app, req).await;
        assert_eq!(body["type"], "hold-that-thought");
        let msg = h.spool.drain().pop().unwrap();
        assert_eq!(msg.item.unwrap().tags, vec!["ideas", "unsorted"]);
    }

    #[tokio::test]
    async fn capture_token_cannot_read_items() {
        let h = harness();
        let app = router().with_state(h.state);
        let req = Request::post("/api/v1/query")
            .header("authorization", "Bearer cap")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let (status, body) = call(app, req).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "forbidden");
    }

    #[tokio::test]
    async fn empty_capture_is_spooled_not_rejected() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let req = Request::post("/api/v1/capture").header("authorization", "Bearer cap").body(Body::from("")).unwrap();
        let (status, body) = call(app, req).await;
        assert_eq!(status, StatusCode::ACCEPTED, "invariant 1: never reject after auth");
        assert!(body["item_id"].is_null());
        let msg = h.spool.drain().pop().unwrap();
        crate::ingest::process_capture(&h.state, &msg).await.unwrap();
        assert!(h.store.capture(msg.capture.id).is_some(), "raw capture persisted even with no item");
    }

    /// The exact request the iOS Shortcut in docs/ingest.md sends: *Get Contents of URL*,
    /// POST, Request Body JSON with `text` (the dictated or shared text) and `tags`.
    #[tokio::test]
    async fn ios_shortcut_request_captures_with_a_capture_only_token() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let shortcut = |text: &str| {
            Request::post("/api/v1/capture")
                .header("authorization", "Bearer cap")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({ "text": text, "tags": ["phone"] }).to_string()))
                .unwrap()
        };
        let (status, body) = call(app.clone(), shortcut("todo: call the dentist")).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(body["type"], "todo");
        let (_, body) = call(app.clone(), shortcut("https://example.com/article\nread later")).await;
        assert_eq!(body["type"], "hold-that-thought");
        let msgs = h.spool.drain();
        assert_eq!(msgs.len(), 2);
        for m in &msgs {
            assert_eq!(m.capture.source.label.as_deref(), Some("phone"), "token name becomes source.label");
            crate::ingest::process_capture(&h.state, m).await.unwrap();
        }
        let todo = msgs[0].item.as_ref().unwrap();
        assert_eq!(todo.title, "call the dentist");
        assert_eq!(todo.tags, vec!["phone"]);
        assert_eq!(msgs[1].item.as_ref().unwrap().title, "https://example.com/article");

        // The same token can't do anything else from the phone.
        let req = Request::get("/api/v1/tokens").header("authorization", "Bearer cap").body(Body::empty()).unwrap();
        assert_eq!(call(app, req).await.0, StatusCode::FORBIDDEN);
    }

    const WEBHOOK_CFG: &str = r#"
        timezone = "UTC"
        [[webhook]]
        source = "github"
        token_sha256 = "f3dcb9c3b9b8e2e5b98c1ea9bd5a0c6c1c4d8f4c4f1bb1ad1e4cf5a2e1b3b0c1"
        map = { title = "$.issue.title", text = "$.issue.body", tags = ["github", "$.issue.labels[*].name"], type = "todo" }
        [[webhook]]
        source = "raw"
        token_sha256 = "f3dcb9c3b9b8e2e5b98c1ea9bd5a0c6c1c4d8f4c4f1bb1ad1e4cf5a2e1b3b0c1"
    "#;

    fn webhook_harness() -> crate::testing::Harness {
        let cfg = WEBHOOK_CFG.replace(
            "f3dcb9c3b9b8e2e5b98c1ea9bd5a0c6c1c4d8f4c4f1bb1ad1e4cf5a2e1b3b0c1",
            &crate::auth::sha256_hex("hook"),
        );
        crate::testing::harness_with(&cfg, cairn_http::FakeTransport::default())
    }

    fn webhook(source: &str, token: &str, body: &str) -> Request<Body> {
        Request::post(format!("/ingest/webhook/{source}"))
            .header("x-cairn-token", token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn webhook_map_turns_a_delivery_into_a_typed_item() {
        let h = webhook_harness();
        let app = router().with_state(h.state.clone());
        let delivery =
            r#"{"action":"opened","issue":{"title":"Login broken","body":"Since rc.2","labels":[{"name":"Bug"}]}}"#;
        let (status, body) = call(app, webhook("github", "hook", delivery)).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(body["type"], "todo");
        let msg = h.spool.drain().pop().unwrap();
        assert_eq!(msg.capture.source.kind, cairn_domain::SourceKind::Webhook);
        assert_eq!(msg.capture.body["raw"]["action"], "opened", "the delivery is kept on the capture");
        crate::ingest::process_capture(&h.state, &msg).await.unwrap();
        let item = h.state.store.get_item(msg.item.unwrap().id).await.unwrap().unwrap();
        assert_eq!(item.title, "Login broken");
        assert_eq!(item.payload["text"], "Login broken\n\nSince rc.2");
        assert_eq!(item.tags, vec!["bug", "github"]);
    }

    #[tokio::test]
    async fn webhook_without_a_usable_map_is_kept_tagged_unmapped() {
        let h = webhook_harness();
        let app = router().with_state(h.state.clone());
        // `github` map finds nothing in this delivery; `raw` has no map at all.
        for source in ["github", "raw"] {
            let (status, body) =
                call(app.clone(), webhook(source, "hook", r#"{"zen":"Keep it logically awesome."}"#)).await;
            assert_eq!(status, StatusCode::ACCEPTED);
            assert_eq!(body["type"], "hold-that-thought");
            let item = h.spool.drain().pop().unwrap().item.unwrap();
            assert!(item.tags.contains(&"unmapped".to_string()));
            assert!(item.tags.contains(&source.to_string()));
            assert!(item.title.contains("Keep it logically awesome."));
        }
    }

    #[tokio::test]
    async fn webhook_needs_the_token_of_its_own_source() {
        let h = webhook_harness();
        let app = router().with_state(h.state.clone());
        for (source, token) in [("github", "wrong"), ("nope", "hook")] {
            let (status, _) = call(app.clone(), webhook(source, token, "{}")).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        let req = Request::post("/ingest/webhook/github").body(Body::from("{}")).unwrap();
        assert_eq!(call(app, req).await.0, StatusCode::UNAUTHORIZED);
        assert!(h.spool.drain().is_empty());
    }

    #[test]
    fn a_bad_webhook_path_stops_config_parsing() {
        let cfg = "[[webhook]]\nsource = \"x\"\ntoken_sha256 = \"00\"\nmap = { text = \"$..body\" }";
        let e = crate::CoreConfig::parse(cfg).unwrap_err().to_string();
        assert!(e.contains("recursive descent"), "{e}");
    }

    #[tokio::test]
    async fn patching_a_reminder_rearms_the_scheduler_and_updates_idx() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let req = Request::post("/api/v1/capture")
            .header("authorization", "Bearer cap")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"type":"reminder","payload":{"message":"dmv","fire_at":"2030-01-01T09:00:00Z","state":"pending"}}"#,
            ))
            .unwrap();
        let (_, body) = call(app.clone(), req).await;
        let id = body["item_id"].as_str().unwrap().to_string();
        for m in h.spool.drain() {
            crate::ingest::process_capture(&h.state, &m).await.unwrap();
        }
        let before = h.scheduler.0.load(std::sync::atomic::Ordering::SeqCst);
        let req = Request::patch(format!("/api/v1/items/{id}"))
            .header("authorization", "Bearer ui")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"payload":{"state":"cancelled"}}"#))
            .unwrap();
        let (status, body) = call(app, req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["idx"]["state"], "cancelled", "idx follows payload");
        assert!(h.scheduler.0.load(std::sync::atomic::Ordering::SeqCst) > before);
    }

    fn json_req(method: &str, uri: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", "Bearer ui")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn create_edit_clear_and_trash_an_item_from_the_ui() {
        let h = harness();
        let app = router().with_state(h.state.clone());

        let (status, body) = call(
            app.clone(),
            json_req(
                "POST",
                "/api/v1/items",
                r#"{"type":"todo","payload":{"text":"Pay rent","due":"2030-01-01T09:00:00Z","priority":2},"tags":["Home","home"," "]}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["title"], "Pay rent");
        assert_eq!(body["tags"], json!(["home"]), "normalized, deduped, blanks dropped");
        assert_eq!(body["source"]["kind"], "ui");
        assert!(body["idx"]["due"].is_string());
        let id = body["id"].as_str().unwrap().to_string();
        assert_eq!(h.hub.0.lock().unwrap().last().map(|e| e.kind.clone()), Some("item.created".into()));

        // null clears an optional field, from payload and idx alike
        let (status, body) = call(
            app.clone(),
            json_req("PATCH", &format!("/api/v1/items/{id}"), r#"{"payload":{"due":null,"text":"Pay the rent"}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["payload"].get("due").is_none(), "{body}");
        assert!(body["idx"].get("due").is_none(), "{body}");
        assert_eq!(body["idx"]["priority"], 2);
        assert_eq!(body["title"], "Pay the rent");
        let stored = h.state.store.get_item(id.parse().unwrap()).await.unwrap().unwrap();
        assert!(!stored.payload.contains_key("due") && !stored.idx.contains_key("due"));

        // a required field can't be cleared
        let (status, body) =
            call(app.clone(), json_req("PATCH", &format!("/api/v1/items/{id}"), r#"{"payload":{"text":null}}"#)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "invalid_payload");

        // "delete" in the UI is a move to trash, and restorable
        let (status, _) =
            call(app.clone(), json_req("POST", &format!("/api/v1/items/{id}/lifecycle"), r#"{"to":"trashed"}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, listed) = call(app.clone(), json_req("POST", "/api/v1/query", r#"{"lifecycle":["trashed"]}"#)).await;
        assert_eq!(listed.as_array().unwrap().len(), 1);
        let (_, active) = call(app, json_req("POST", "/api/v1/query", "{}")).await;
        assert!(active.as_array().unwrap().is_empty(), "trashed items leave default views");
    }

    #[tokio::test]
    async fn create_rejects_bad_payloads_and_scheduler_only_types() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        for (body, code) in [
            (r#"{"type":"todo","payload":{"text":""}}"#, "invalid_payload"),
            (r#"{"type":"todo","payload":{"text":"x","colour":"red"}}"#, "invalid_payload"),
            (r#"{"type":"nope","payload":{}}"#, "unknown_type"),
            (r#"{"type":"task-run","payload":{}}"#, "not_creatable"),
            (r#"{"type":"task","payload":{}}"#, "not_creatable"),
        ] {
            let (status, got) = call(app.clone(), json_req("POST", "/api/v1/items", body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {got}");
            assert_eq!(got["error"]["code"], code, "{body}");
        }
        let req = Request::post("/api/v1/items")
            .header("authorization", "Bearer cap")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"type":"todo","payload":{"text":"x"}}"#))
            .unwrap();
        assert_eq!(call(app, req).await.0, StatusCode::FORBIDDEN, "capture tokens only capture");
        assert!(h.state.store.query_items(&Query::default(), Utc::now()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn unlink_deletes_the_edge_and_404s_when_gone() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let mut ids = vec![];
        for text in ["a", "b"] {
            let (_, body) = call(
                app.clone(),
                json_req(
                    "POST",
                    "/api/v1/items",
                    &format!(r#"{{"type":"hold-that-thought","payload":{{"text":"{text}"}}}}"#),
                ),
            )
            .await;
            ids.push(body["id"].as_str().unwrap().to_string());
        }
        let (status, edge) = call(
            app.clone(),
            json_req(
                "POST",
                "/api/v1/edges",
                &format!(r#"{{"from":"{}","to":"{}","kind":"relates"}}"#, ids[0], ids[1]),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let eid = edge["id"].as_str().unwrap();

        let (status, _) = call(app.clone(), json_req("DELETE", &format!("/api/v1/edges/{eid}"), "")).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, edges) = call(app.clone(), json_req("GET", &format!("/api/v1/items/{}/edges", ids[0]), "")).await;
        assert!(edges.as_array().unwrap().is_empty());
        let (status, body) = call(app, json_req("DELETE", &format!("/api/v1/edges/{eid}"), "")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    #[tokio::test]
    async fn types_advertise_schema_and_creatable() {
        let h = harness();
        let app = router().with_state(h.state);
        let (_, body) = call(app, json_req("GET", "/api/v1/types", "")).await;
        let types = body["types"].as_array().unwrap();
        let get = |n: &str| types.iter().find(|t| t["name"] == n).unwrap().clone();
        assert_eq!(get("todo")["schema"], "/plugins/types/todo/schema.json");
        assert_eq!(get("todo")["creatable"], true);
        assert_eq!(get("task-run")["creatable"], false);
    }
}
