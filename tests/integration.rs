//! HTTP-level integration tests: real routes, real Postgres.
//!
//! Run with a test database (the tests TRUNCATE `tasks` — never point
//! this at the dev database):
//!
//! ```cmd
//! set DATABASE_URL=postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api_test
//! cargo test --test integration
//! ```
//!
//! Without `DATABASE_URL` the tests print a skip note and pass, so plain
//! `cargo test` stays DB-free.

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use rust_rl_task_api::{build_app, AppState};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

fn db_url() -> Option<String> {
    std::env::var("DATABASE_URL").ok().filter(|u| !u.trim().is_empty())
}

async fn call(app: &axum::Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("Content-Type", "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn full_task_lifecycle() {
    let Some(url) = db_url() else {
        eprintln!("skipping integration test: DATABASE_URL is not set (see tests/integration.rs header)");
        return;
    };
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("DATABASE_URL must point at a running Postgres");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations must run");
    sqlx::query("TRUNCATE tasks").execute(&pool).await.unwrap();

    let app = build_app(AppState { pool });

    // Health / readiness.
    let (status, body) = call(&app, "GET", "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    let (status, _) = call(&app, "GET", "/ready", None).await;
    assert_eq!(status, StatusCode::OK);

    // Create.
    let (status, created) = call(
        &app,
        "POST",
        "/tasks",
        Some(json!({
            "title": "integration probe",
            "kind": "math",
            "priority": 10,
            "payload": {"expected_answer": "42", "required_fields": ["reasoning"]},
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["status"], "pending");
    let id = created["id"].as_str().unwrap().to_string();

    // List + get.
    let (status, list) = call(&app, "GET", "/tasks", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 1);
    let (status, got) = call(&app, "GET", &format!("/tasks/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["title"], "integration probe");

    // Claim, then a second claim must find the queue empty (409).
    let (status, claimed) = call(&app, "POST", "/tasks/claim", Some(json!({"worker_id": "w1"}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(claimed["status"], "claimed");
    assert_eq!(claimed["worker_id"], "w1");
    let (status, _) = call(&app, "POST", "/tasks/claim", Some(json!({"worker_id": "w2"}))).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Evaluate a wrong answer (preview only — state must not change).
    let (status, ev) = call(
        &app,
        "POST",
        &format!("/tasks/{id}/evaluate"),
        Some(json!({"result": {"answer": "43", "reasoning": "guess"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ev["score"], 60.0);
    let (status, still) = call(&app, "GET", &format!("/tasks/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(still["status"], "claimed");

    // Complete with the right answer; wrong worker must be rejected first.
    let (status, _) = call(
        &app,
        "POST",
        &format!("/tasks/{id}/complete"),
        Some(json!({"result": {"answer": "42", "reasoning": "6x7"}, "worker_id": "w2"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, done) = call(
        &app,
        "POST",
        &format!("/tasks/{id}/complete"),
        Some(json!({"result": {"answer": "42", "reasoning": "6x7"}, "worker_id": "w1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(done["status"], "completed");
    assert_eq!(done["score"], 100.0);

    // Fail path on a fresh task: fail -> pending with next_retry_at, then retry resets.
    let (_, second) = call(
        &app,
        "POST",
        "/tasks",
        Some(json!({"title": "fail probe", "kind": "math", "payload": {}})),
    )
    .await;
    let id2 = second["id"].as_str().unwrap().to_string();
    let (_, _) = call(&app, "POST", "/tasks/claim", Some(json!({"worker_id": "w1"}))).await;
    let (status, failed) = call(
        &app,
        "POST",
        &format!("/tasks/{id2}/fail"),
        Some(json!({"error": "boom", "worker_id": "w1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(failed["status"], "pending");
    assert!(failed["next_retry_at"].is_string());
    let (status, reset) = call(&app, "POST", &format!("/tasks/{id2}/retry"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["status"], "pending");
    assert_eq!(reset["attempts"], 0);
    assert!(reset["next_retry_at"].is_null());

    // Delete.
    let (status, _) = call(&app, "DELETE", &format!("/tasks/{id2}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&app, "GET", &format!("/tasks/{id2}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
