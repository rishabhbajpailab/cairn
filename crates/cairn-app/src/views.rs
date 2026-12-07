//! Saved views (docs/data-model.md § View): canvases with their own layout, saved table
//! filters. Layout lives on the view, never on the item (invariant 4).
//!
//! `GET/POST /api/v1/views`, `GET/PATCH/DELETE /api/v1/views/{id}`,
//! `PUT /api/v1/views/{id}/layout`. Every change goes through `Store::apply`, so it's in the
//! ops log and can be undone.

use crate::auth::Scope;
use crate::error::ApiError;
use crate::ports::ChangeEvent;
use crate::state::AppState;
use axum::extract::{Path, Query as QueryParams, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use cairn_domain::{Actor, Id, LayoutEntry, Op, OpKind, Query, View, ViewKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const NAME_MAX: usize = 80;
/// Most layout entries one request may set (a whole canvas after "tidy up", say).
pub const LAYOUT_MAX: usize = 1000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/views", get(list).post(create))
        .route("/api/v1/views/{id}", get(read).patch(update).delete(remove))
        .route("/api/v1/views/{id}/layout", put(layout))
}

fn parse_id(s: &str) -> Result<Id, ApiError> {
    s.parse().map_err(|_| ApiError::bad_request("invalid id"))
}

fn check_name(name: &str) -> Result<String, ApiError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > NAME_MAX {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_name",
            format!("a view needs a name of 1 to {NAME_MAX} characters"),
        ));
    }
    Ok(n.to_string())
}

fn check_entry(e: &LayoutEntry) -> Result<(), ApiError> {
    let ok = [Some(e.x), Some(e.y), e.w, e.h].into_iter().flatten().all(|v| v.is_finite() && v.abs() < 1e7);
    if ok {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_layout", "positions must be finite numbers"))
    }
}

async fn changed(st: &AppState, id: Id) {
    st.hub.publish(&ChangeEvent { kind: "view.changed".into(), id }).await;
}

#[derive(Deserialize)]
struct ListParams {
    kind: Option<ViewKind>,
}

async fn list(
    State(st): State<AppState>,
    headers: HeaderMap,
    QueryParams(p): QueryParams<ListParams>,
) -> Result<Json<Value>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    let views: Vec<View> =
        st.store.list_views().await?.into_iter().filter(|v| p.kind.is_none_or(|k| v.kind == k)).collect();
    Ok(Json(json!({ "views": views })))
}

#[derive(Deserialize)]
struct CreateBody {
    kind: ViewKind,
    name: String,
    #[serde(default)]
    query: Query,
    #[serde(default)]
    config: Map<String, Value>,
}

async fn create(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<CreateBody>,
) -> Result<(StatusCode, Json<View>), ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let view = View {
        id: Id::new(),
        kind: b.kind,
        name: check_name(&b.name)?,
        query: b.query,
        layout: BTreeMap::new(),
        config: b.config,
    };
    st.store.apply(vec![Op::new(Actor::User, OpKind::ViewCreate { view: view.clone() })]).await?;
    changed(&st, view.id).await;
    Ok((StatusCode::CREATED, Json(view)))
}

async fn read(State(st): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Result<Json<View>, ApiError> {
    st.tokens.check(&headers, Scope::Read)?;
    let id = parse_id(&id)?;
    st.store.get_view(id).await?.map(Json).ok_or_else(|| ApiError::not_found(format!("view {id}")))
}

#[derive(Deserialize)]
struct UpdateBody {
    name: Option<String>,
    query: Option<Query>,
    config: Option<Map<String, Value>>,
}

async fn update(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<UpdateBody>,
) -> Result<Json<View>, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    let name = b.name.as_deref().map(check_name).transpose()?;
    st.store
        .apply(vec![Op::new(Actor::User, OpKind::ViewUpdate { id, name, query: b.query, config: b.config })])
        .await?;
    changed(&st, id).await;
    st.store.get_view(id).await?.map(Json).ok_or_else(|| ApiError::not_found(format!("view {id}")))
}

async fn remove(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    st.store.apply(vec![Op::new(Actor::User, OpKind::ViewDelete { id })]).await?;
    changed(&st, id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `{ "entries": { "<item id>": { "x": 0, "y": 0 } | null } }`: set or clear where items sit
/// on this view, as one batch (one undo step).
#[derive(Deserialize)]
struct LayoutBody {
    entries: BTreeMap<Id, Option<LayoutEntry>>,
}

async fn layout(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<LayoutBody>,
) -> Result<StatusCode, ApiError> {
    st.tokens.check(&headers, Scope::Write)?;
    let id = parse_id(&id)?;
    if b.entries.is_empty() {
        return Ok(StatusCode::NO_CONTENT);
    }
    if b.entries.len() > LAYOUT_MAX {
        return Err(ApiError::bad_request(format!("at most {LAYOUT_MAX} entries per request")));
    }
    for e in b.entries.values().flatten() {
        check_entry(e)?;
    }
    let ops = b
        .entries
        .into_iter()
        .map(|(item, entry)| Op::new(Actor::User, OpKind::ViewLayout { id, item, entry }))
        .collect();
    st.store.apply(ops).await?;
    changed(&st, id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use crate::api::router;
    use crate::testing::{call, harness};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};

    fn req(method: &str, path: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer ui")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn canvas_view_keeps_its_layout_and_undo_moves_cards_back() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let (s, v) =
            call(app.clone(), req("POST", "/api/v1/views", json!({ "kind": "canvas", "name": "  Home " }))).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        assert_eq!(v["name"], "Home");
        let id = v["id"].as_str().unwrap().to_string();
        let (_, item) =
            call(app.clone(), req("POST", "/api/v1/items", json!({ "type": "todo", "payload": { "text": "A" } })))
                .await;
        let item = item["id"].as_str().unwrap().to_string();

        let layout = format!("/api/v1/views/{id}/layout");
        let put = |x: f64| req("PUT", &layout, json!({ "entries": { item.clone(): { "x": x, "y": 10.0 } } }));
        assert_eq!(call(app.clone(), put(100.0)).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(app.clone(), put(300.0)).await.0, StatusCode::NO_CONTENT);
        let (_, got) = call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await;
        assert_eq!(got["layout"][&item]["x"], 300.0);

        let (_, hist) = call(app.clone(), req("GET", "/api/v1/history", Value::Null)).await;
        assert_eq!(hist["undo"]["summary"], "Moved a card");
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        let (_, got) = call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await;
        assert_eq!(got["layout"][&item]["x"], 100.0);
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        let (_, got) = call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await;
        assert!(got["layout"].get(&item).is_none(), "first placement undone: {got}");

        // Clearing an entry, listing by kind, renaming, deleting (and undoing the delete).
        call(app.clone(), put(5.0)).await;
        call(app.clone(), req("PUT", &layout, json!({ "entries": { item.clone(): null } }))).await;
        let (_, got) = call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await;
        assert!(got["layout"].get(&item).is_none());
        call(
            app.clone(),
            req(
                "POST",
                "/api/v1/views",
                json!({ "kind": "table", "name": "Due soon", "query": { "types": ["todo"] } }),
            ),
        )
        .await;
        let (_, list) = call(app.clone(), req("GET", "/api/v1/views?kind=canvas", Value::Null)).await;
        assert_eq!(list["views"].as_array().unwrap().len(), 1);
        let (s, got) = call(app.clone(), req("PATCH", &format!("/api/v1/views/{id}"), json!({ "name": "Work" }))).await;
        assert_eq!((s, got["name"].as_str()), (StatusCode::OK, Some("Work")));
        assert_eq!(
            call(app.clone(), req("DELETE", &format!("/api/v1/views/{id}"), Value::Null)).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await.0,
            StatusCode::NOT_FOUND
        );
        call(app.clone(), req("POST", "/api/v1/undo", json!({}))).await;
        let (s, got) = call(app.clone(), req("GET", &format!("/api/v1/views/{id}"), Value::Null)).await;
        assert_eq!((s, got["name"].as_str()), (StatusCode::OK, Some("Work")));
    }

    #[tokio::test]
    async fn bad_views_and_layouts_are_refused() {
        let h = harness();
        let app = router().with_state(h.state.clone());
        let (s, b) = call(app.clone(), req("POST", "/api/v1/views", json!({ "kind": "canvas", "name": " " }))).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid_name")));
        let missing = cairn_domain::Id::new();
        let body = json!({ "entries": { cairn_domain::Id::new().to_string(): { "x": 1.0, "y": 1.0 } } });
        let (s, _) = call(app.clone(), req("PUT", &format!("/api/v1/views/{missing}/layout"), body)).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let r = Request::post("/api/v1/views")
            .header("authorization", "Bearer cap")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "kind": "canvas", "name": "x" }).to_string()))
            .unwrap();
        assert_eq!(call(app.clone(), r).await.0, StatusCode::FORBIDDEN);
    }
}
