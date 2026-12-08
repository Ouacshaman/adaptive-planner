use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use planner::{router, AppState, Planner};
use serde_json::Value;
use tower::ServiceExt;

async fn app() -> (axum::Router, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let planner = Planner::open(&dir.path().join("api.db")).await.unwrap();
    (router(AppState { planner }), dir)
}

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, value)
}

fn post(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn duplicate_titles_are_created_and_bad_json_is_an_error() {
    let (app, _dir) = app().await;
    let first = send(
        &app,
        post(
            "/api/tasks",
            r#"{"title":"Pay rent","estimate_minutes":30,"source":"finn","tags":["bills"]}"#,
        ),
    )
    .await;
    let second = send(
        &app,
        post(
            "/api/tasks",
            r#"{"title":"Pay rent","estimate_minutes":45,"source":"finn"}"#,
        ),
    )
    .await;
    assert_eq!(first.0, StatusCode::CREATED, "{}", first.1);
    assert_eq!(second.0, StatusCode::CREATED, "{}", second.1);
    assert_ne!(first.1["id"], second.1["id"]);
    assert!(first.1["id"].as_str().unwrap().len() > 8);
    assert_eq!(first.1["source"], "finn");
    assert_eq!(first.1["tags"][0], "bills");

    let bad = send(&app, post("/api/tasks", "{")).await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
    assert!(bad.1["error"].as_str().unwrap().contains("invalid JSON"));
    assert!(!bad.1["error"].as_str().unwrap().is_empty());

    let empty = send(&app, post("/api/tasks", r#"{"title":"   "}"#)).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    assert!(empty.1["error"].as_str().unwrap().contains("title"));

    let listed = send(
        &app,
        Request::builder()
            .uri("/api/tasks")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(listed.0, StatusCode::OK);
    assert_eq!(listed.1.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn task_can_be_read_updated_completed_and_deleted() {
    let (app, _dir) = app().await;
    let created = send(
        &app,
        post(
            "/api/tasks",
            r#"{"title":"Draft outline","estimate_minutes":60,"priority":4}"#,
        ),
    )
    .await;
    let id = created.1["id"].as_str().unwrap().to_string();

    let fetched = send(
        &app,
        Request::builder()
            .uri(format!("/api/tasks/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(fetched.0, StatusCode::OK);
    assert_eq!(fetched.1["title"], "Draft outline");

    let patched = send(
        &app,
        Request::builder()
            .method("PATCH")
            .uri(format!("/api/tasks/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"title":"Draft the outline","priority":5}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(patched.0, StatusCode::OK, "{}", patched.1);
    assert_eq!(patched.1["title"], "Draft the outline");
    assert_eq!(patched.1["priority"], 5);

    let done = send(
        &app,
        post(
            &format!("/api/tasks/{id}/complete"),
            r#"{"actual_minutes":30}"#,
        ),
    )
    .await;
    assert_eq!(done.0, StatusCode::OK, "{}", done.1);
    assert_eq!(done.1["previous_estimate_minutes"], 60);
    assert_eq!(done.1["estimate_minutes"], 50);
    assert_eq!(done.1["task"]["initial_estimate_minutes"], 60);
    assert_eq!(done.1["task"]["status"], "completed");

    let missing = send(
        &app,
        Request::builder()
            .uri("/api/tasks/not-a-uuid")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(missing.0, StatusCode::BAD_REQUEST);

    let removed = send(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/tasks/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(removed.0, StatusCode::OK, "{}", removed.1);
    assert_eq!(removed.1["deleted"], true);

    let gone = send(
        &app,
        Request::builder()
            .uri(format!("/api/tasks/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(gone.0, StatusCode::NOT_FOUND);
    assert!(gone.1["error"].is_string());
}

#[tokio::test]
async fn plan_orders_a_dependency_and_lists_overdue_work() {
    let (app, _dir) = app().await;
    let outline = send(
        &app,
        post(
            "/api/tasks",
            r#"{"title":"Outline","estimate_minutes":30,"priority":2,"deadline":"2026-12-20"}"#,
        ),
    )
    .await;
    let outline_id = outline.1["id"].as_str().unwrap();
    let draft = send(
        &app,
        post(
            "/api/tasks",
            &format!(r#"{{"title":"Draft","estimate_minutes":30,"priority":5,"deadline":"2026-12-20","depends_on":["{outline_id}"]}}"#),
        ),
    )
    .await;
    assert_eq!(draft.0, StatusCode::CREATED, "{}", draft.1);

    let plan = send(
        &app,
        post(
            "/api/plan/generate",
            r#"{"start":"2026-12-08","end":"2026-12-12"}"#,
        ),
    )
    .await;
    assert_eq!(plan.0, StatusCode::OK, "{}", plan.1);
    let mut times = Vec::new();
    for day in plan.1["days"].as_array().unwrap() {
        for block in day["blocks"].as_array().unwrap() {
            times.push((
                block["title"].as_str().unwrap().to_string(),
                block["starts_at"].as_str().unwrap().to_string(),
            ));
        }
    }
    let outline_at = times
        .iter()
        .find(|(title, _)| title == "Outline")
        .unwrap()
        .1
        .clone();
    let draft_at = times
        .iter()
        .find(|(title, _)| title == "Draft")
        .unwrap()
        .1
        .clone();
    assert!(
        outline_at < draft_at,
        "outline {outline_at} should precede draft {draft_at}"
    );

    let late = send(&app, post("/api/tasks", r#"{"title":"Late bill","estimate_minutes":15,"deadline":"2020-01-01","source":"finn"}"#)).await;
    assert_eq!(late.0, StatusCode::CREATED, "{}", late.1);
    let overdue = send(
        &app,
        Request::builder()
            .uri("/api/overdue")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(overdue.0, StatusCode::OK, "{}", overdue.1);
    assert!(overdue
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["task"]["title"] == "Late bill"));
}

#[tokio::test]
async fn skip_flags_a_task_and_hours_round_trip() {
    let (app, _dir) = app().await;
    let created = send(
        &app,
        post("/api/tasks", r#"{"title":"Stretch","estimate_minutes":20}"#),
    )
    .await;
    let id = created.1["id"].as_str().unwrap();
    for _ in 0..3 {
        let skipped = send(&app, post(&format!("/api/tasks/{id}/skip"), "{}")).await;
        assert_eq!(skipped.0, StatusCode::OK, "{}", skipped.1);
    }
    let task = send(
        &app,
        Request::builder()
            .uri(format!("/api/tasks/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(task.1["skip_count"], 3);
    assert_eq!(task.1["flagged"], true);
    let risks = send(
        &app,
        Request::builder()
            .uri("/api/at-risk")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(risks.0, StatusCode::OK, "{}", risks.1);
    assert!(risks
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|risk| risk["reason"] == "repeatedly_skipped"));

    let saved = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/api/availability")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"windows":[{"weekday":0,"start":"09:00","end":"12:00","label":"focus"}]}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(saved.0, StatusCode::OK, "{}", saved.1);
    assert_eq!(saved.1["windows"].as_array().unwrap().len(), 1);
    let hours = send(
        &app,
        Request::builder()
            .uri("/api/availability")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(hours.1["windows"][0]["start"], "09:00");

    let block = send(
        &app,
        post("/api/blocks", r#"{"kind":"blocked","starts_at":"2026-12-09T09:00","ends_at":"2026-12-09T17:00","label":"shift"}"#),
    )
    .await;
    assert_eq!(block.0, StatusCode::CREATED, "{}", block.1);
    assert_eq!(block.1["label"], "shift");

    let past = send(
        &app,
        post(
            &format!("/api/tasks/{id}/snooze"),
            r#"{"until":"2000-01-01T00:00"}"#,
        ),
    )
    .await;
    assert_eq!(past.0, StatusCode::BAD_REQUEST);
    assert!(past.1["error"].as_str().unwrap().contains("future"));
}

#[tokio::test]
async fn pages_and_static_files_load_without_a_network() {
    let (app, _dir) = app().await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/today")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(html.contains("Today"));
    assert!(html.contains("manifest.webmanifest"));
    assert!(html.contains("/static/js/htmx.min.js"));

    let css = app
        .oneshot(
            Request::builder()
                .uri("/static/js/htmx.min.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(css.status(), StatusCode::OK);
    let _keep = PathBuf::new();
}
