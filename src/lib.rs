//! rust-rl-task-api — training-task queue API.
//!
//! Routes (see docs/API.md for the full contract):
//! * `GET  /health` / `GET /ready` — liveness / DB readiness probes.
//! * `GET  /tasks`, `POST /tasks`, `GET /tasks/{id}`, `PATCH /tasks/{id}`,
//!   `DELETE /tasks/{id}` — task CRUD.
//! * `POST /tasks/claim` — claim one pending task with
//!   `SELECT ... FOR UPDATE SKIP LOCKED` (see [`claim_task`]).
//! * `POST /tasks/{id}/complete`, `POST /tasks/{id}/fail`,
//!   `POST /tasks/{id}/retry` — task lifecycle.
//! * `POST /tasks/{id}/evaluate` — deterministic rubric evaluation
//!   (see [`eval`]) without changing task state.
//!
//! The static dashboard in `static/` is served from `/` as a fallback
//! service, so the same binary serves both API and UI.

pub mod eval;

use std::time::Duration;

use axum::{
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use thiserror::Error;
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use uuid::Uuid;

pub use eval::{evaluate, CheckResult, Evaluation};

// ---------------------------------------------------------------------------
// State & errors
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// Shared demo key for the mutating endpoints. `None` means no key is
    /// configured, which the middleware treats as "deny every write" — the
    /// guard fails closed rather than open.
    pub api_key: Option<String>,
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("task not found")]
    NotFound,
    #[error("no claimable task available")]
    NoTaskAvailable,
    #[error("invalid request: {0}")]
    BadRequest(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            ApiError::NotFound => (StatusCode::NOT_FOUND, self.to_string()),
            ApiError::NoTaskAvailable => (StatusCode::CONFLICT, self.to_string()),
            ApiError::BadRequest(_) => (StatusCode::BAD_REQUEST, self.to_string()),
            ApiError::Conflict(_) => (StatusCode::CONFLICT, self.to_string()),
            ApiError::Db(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "database error".to_string(),
            ),
        };
        tracing::error!(error = %self, status = %status.as_u16(), "request failed");
        (status, Json(json!({ "error": message }))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

/// Compare the configured key with the caller-supplied one.
///
/// Fails closed: an unset key (`None`) never matches, and a missing header
/// never matches. The byte loop accumulates XOR differences instead of
/// short-circuiting, so the comparison does not leak how many leading bytes
/// were correct; only the length check is visible.
pub fn api_key_valid(expected: &Option<String>, provided: Option<&str>) -> bool {
    match (expected.as_deref(), provided) {
        (Some(expected), Some(provided)) => {
            let a = expected.as_bytes();
            let b = provided.as_bytes();
            if a.len() != b.len() {
                return false;
            }
            let mut diff = 0u8;
            for (x, y) in a.iter().zip(b.iter()) {
                diff |= x ^ y;
            }
            diff == 0
        }
        _ => false,
    }
}

/// Middleware guarding the mutating routes: `X-Api-Key` must match the
/// configured key. Reads stay public and are never routed through this.
async fn require_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    let provided = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    if api_key_valid(&state.api_key, provided) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing or invalid API key" })),
        )
            .into_response()
    }
}

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Task {
    pub id: Uuid,
    pub title: String,
    pub kind: String,
    pub payload: Value,
    pub priority: i32,
    pub status: String,
    pub worker_id: Option<String>,
    pub result: Option<Value>,
    pub score: Option<f64>,
    pub attempts: i32,
    pub max_attempts: i32,
    pub next_retry_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub claimed_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct CreateTask {
    pub title: String,
    pub kind: String,
    #[serde(default = "default_payload")]
    pub payload: Value,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: i32,
}

fn default_payload() -> Value {
    json!({})
}
fn default_max_attempts() -> i32 {
    3
}

#[derive(Debug, Deserialize)]
pub struct UpdateTask {
    pub title: Option<String>,
    pub kind: Option<String>,
    pub payload: Option<Value>,
    pub priority: Option<i32>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}
fn default_limit() -> i64 {
    50
}

#[derive(Debug, Deserialize)]
pub struct ClaimRequest {
    pub worker_id: String,
}

#[derive(Debug, Deserialize)]
pub struct CompleteRequest {
    pub result: Value,
    /// Optional worker id; when given, the task must be claimed by that worker.
    pub worker_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FailRequest {
    pub error: Option<String>,
    pub worker_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EvaluateRequest {
    pub result: Value,
}

#[derive(Debug, Serialize)]
pub struct EvaluateResponse {
    pub task_id: Uuid,
    pub score: f64,
    pub checks: Vec<CheckResult>,
    pub passed: usize,
    pub total: usize,
}

const VALID_STATUSES: [&str; 5] = ["pending", "claimed", "running", "completed", "failed"];

fn task_from_row(row: &sqlx::postgres::PgRow) -> Task {
    // `score` is stored as NUMERIC and selected as `score::text AS
    // score_text`, so it arrives as an optional string we parse back.
    let score_text: Option<String> = row.get("score_text");
    Task {
        id: row.get("id"),
        title: row.get("title"),
        kind: row.get("kind"),
        payload: row.get("payload"),
        priority: row.get("priority"),
        status: row.get("status"),
        worker_id: row.get("worker_id"),
        result: row.get("result"),
        score: score_text.and_then(|s| s.parse::<f64>().ok()),
        attempts: row.get("attempts"),
        max_attempts: row.get("max_attempts"),
        next_retry_at: row.get("next_retry_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        claimed_at: row.get("claimed_at"),
        completed_at: row.get("completed_at"),
    }
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

pub fn build_app(state: AppState) -> Router {
    // Public: probes, reads, and the dashboard. No key required.
    let public = Router::new()
        .route("/health", get(health))
        .route("/ready", get(readiness))
        .route("/tasks", get(list_tasks))
        .route("/tasks/{id}", get(get_task));

    // Protected: every route that changes data. The middleware runs before
    // the handler, so an unauthenticated write never reaches the database.
    let protected = Router::new()
        .route("/tasks", post(create_task))
        .route("/tasks/claim", post(claim_task))
        .route("/tasks/{id}", patch(update_task).delete(delete_task))
        .route("/tasks/{id}/complete", post(complete_task))
        .route("/tasks/{id}/fail", post(fail_task))
        .route("/tasks/{id}/retry", post(retry_task))
        .route("/tasks/{id}/evaluate", post(evaluate_task))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));

    public
        .merge(protected)
        .fallback_service(tower_http::services::ServeDir::new("static"))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "rust-rl-task-api" }))
}

async fn readiness(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    sqlx::query("SELECT 1").execute(&state.pool).await?;
    Ok(Json(json!({ "status": "ready", "database": "ok" })))
}

async fn list_tasks(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    let limit = q.limit.clamp(1, 200);
    let offset = q.offset.max(0);
    let status = q.status.clone();
    let kind = q.kind.clone();
    let rows = sqlx::query(
        "SELECT id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at \
         FROM tasks \
         WHERE ($1::text IS NULL OR status = $1) \
           AND ($2::text IS NULL OR kind = $2) \
         ORDER BY priority DESC, created_at ASC \
         LIMIT $3 OFFSET $4",
    )
    .bind(status.clone())
    .bind(kind.clone())
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.pool)
    .await?;
    let tasks: Vec<Task> = rows.iter().map(task_from_row).collect();
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tasks \
         WHERE ($1::text IS NULL OR status = $1) \
           AND ($2::text IS NULL OR kind = $2)",
    )
    .bind(status)
    .bind(kind)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "tasks": tasks, "total": total, "limit": limit, "offset": offset })))
}

async fn create_task(
    State(state): State<AppState>,
    Json(body): Json<CreateTask>,
) -> ApiResult<(StatusCode, Json<Task>)> {
    if body.title.trim().is_empty() {
        return Err(ApiError::BadRequest("title must not be empty".into()));
    }
    if body.kind.trim().is_empty() {
        return Err(ApiError::BadRequest("kind must not be empty".into()));
    }
    if body.max_attempts < 1 || body.max_attempts > 10 {
        return Err(ApiError::BadRequest("max_attempts must be between 1 and 10".into()));
    }
    let row = sqlx::query(
        "INSERT INTO tasks (title, kind, payload, priority, max_attempts) \
         VALUES ($1, $2, $3, $4, $5) \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(body.title)
    .bind(body.kind)
    .bind(body.payload)
    .bind(body.priority)
    .bind(body.max_attempts)
    .fetch_one(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(task_from_row(&row))))
}

async fn get_task(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Task>> {
    let row = sqlx::query(
        "SELECT id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at FROM tasks WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(task_from_row(&row)))
}

async fn update_task(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateTask>,
) -> ApiResult<Json<Task>> {
    if let Some(status) = &body.status {
        if !VALID_STATUSES.contains(&status.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "invalid status '{status}'; valid: {}",
                VALID_STATUSES.join(", ")
            )));
        }
    }
    let row = sqlx::query(
        "UPDATE tasks SET \
           title = COALESCE($2, title), \
           kind = COALESCE($3, kind), \
           payload = COALESCE($4, payload), \
           priority = COALESCE($5, priority), \
           status = COALESCE($6, status), \
           updated_at = now() \
         WHERE id = $1 \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(id)
    .bind(body.title)
    .bind(body.kind)
    .bind(body.payload)
    .bind(body.priority)
    .bind(body.status)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(task_from_row(&row)))
}

async fn delete_task(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let res = sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Claim the highest-priority pending task.
///
/// The claim runs inside one transaction:
/// ```sql
/// SELECT ... FROM tasks
///  WHERE status = 'pending'
///    AND (next_retry_at IS NULL OR next_retry_at <= now())
///  ORDER BY priority DESC, created_at ASC
///  LIMIT 1
///  FOR UPDATE SKIP LOCKED
/// ```
/// `FOR UPDATE` takes a row lock so no other transaction can claim the
/// same row; `SKIP LOCKED` makes concurrent claimants skip rows already
/// locked by someone else instead of blocking, so N workers claiming at
/// once each get a different task, or a 409 when the queue is empty.
/// The status flip to `claimed` happens in the same transaction, so the
/// claim is atomic: a task is either claimed by exactly one worker or
/// still pending — never double-claimed.
async fn claim_task(
    State(state): State<AppState>,
    Json(body): Json<ClaimRequest>,
) -> ApiResult<Json<Task>> {
    if body.worker_id.trim().is_empty() {
        return Err(ApiError::BadRequest("worker_id must not be empty".into()));
    }
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at \
         FROM tasks \
         WHERE status = 'pending' \
           AND (next_retry_at IS NULL OR next_retry_at <= now()) \
         ORDER BY priority DESC, created_at ASC \
         LIMIT 1 \
         FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Err(ApiError::NoTaskAvailable);
    };
    let id: Uuid = row.get("id");
    let claimed = sqlx::query(
        "UPDATE tasks SET status = 'claimed', worker_id = $2, claimed_at = now(), \
           attempts = attempts + 1, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(id)
    .bind(&body.worker_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(task_id = %id, worker_id = %body.worker_id, "task claimed");
    Ok(Json(task_from_row(&claimed)))
}

async fn complete_task(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<CompleteRequest>,
) -> ApiResult<Json<Task>> {
    let task = fetch_task(&state.pool, id).await?;
    if task.status == "completed" {
        return Err(ApiError::Conflict("task is already completed".into()));
    }
    if let Some(worker) = &body.worker_id {
        if task.worker_id.as_deref() != Some(worker.as_str()) {
            return Err(ApiError::Conflict(format!(
                "task is claimed by '{}', not '{worker}'",
                task.worker_id.as_deref().unwrap_or("<none>")
            )));
        }
    }
    // The evaluation harness scores the submitted result against the
    // rubric declared in the task payload; the score is stored with the task.
    let evaluation = evaluate(&task.payload, &body.result);
    let row = sqlx::query(
        "UPDATE tasks SET status = 'completed', result = $2, score = $3, \
           completed_at = now(), updated_at = now() \
         WHERE id = $1 \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(id)
    .bind(body.result)
    .bind(evaluation.score)
    .fetch_one(&state.pool)
    .await?;
    tracing::info!(task_id = %id, score = evaluation.score, "task completed");
    Ok(Json(task_from_row(&row)))
}

async fn fail_task(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<FailRequest>,
) -> ApiResult<Json<Task>> {
    let task = fetch_task(&state.pool, id).await?;
    if task.status == "completed" {
        return Err(ApiError::Conflict("task is already completed".into()));
    }
    if let Some(worker) = &body.worker_id {
        if task.worker_id.as_deref() != Some(worker.as_str()) {
            return Err(ApiError::Conflict("task is claimed by a different worker".into()));
        }
    }
    // Exponential backoff: 5s, 10s, 20s, … capped at 300s. Once attempts
    // reach max_attempts the task is terminally failed; otherwise it goes
    // back to pending and becomes claimable again after next_retry_at.
    let attempts = task.attempts;
    let (status, next_retry_at) = if attempts >= task.max_attempts {
        ("failed", None)
    } else {
        let delay_secs = backoff_seconds(attempts);
        (
            "pending",
            Some(Utc::now() + chrono::Duration::seconds(delay_secs)),
        )
    };
    let row = sqlx::query(
        "UPDATE tasks SET status = $2, next_retry_at = $3, worker_id = NULL, \
           updated_at = now() \
         WHERE id = $1 \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(id)
    .bind(status)
    .bind(next_retry_at)
    .fetch_one(&state.pool)
    .await?;
    tracing::info!(task_id = %id, error = ?body.error, status, "task failed; retry scheduled");
    Ok(Json(task_from_row(&row)))
}

async fn retry_task(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Task>> {
    let task = fetch_task(&state.pool, id).await?;
    if task.status == "completed" {
        return Err(ApiError::Conflict("completed tasks cannot be retried".into()));
    }
    let row = sqlx::query(
        "UPDATE tasks SET status = 'pending', next_retry_at = NULL, worker_id = NULL, \
           result = NULL, score = NULL, attempts = 0, claimed_at = NULL, \
           completed_at = NULL, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(task_from_row(&row)))
}

async fn evaluate_task(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<EvaluateRequest>,
) -> ApiResult<Json<EvaluateResponse>> {
    let task = fetch_task(&state.pool, id).await?;
    let evaluation = evaluate(&task.payload, &body.result);
    Ok(Json(EvaluateResponse {
        task_id: task.id,
        score: evaluation.score,
        checks: evaluation.checks,
        passed: evaluation.passed,
        total: evaluation.total,
    }))
}

async fn fetch_task(pool: &PgPool, id: Uuid) -> ApiResult<Task> {
    let row = sqlx::query(
        "SELECT id, title, kind, payload, priority, status, worker_id, result, \
         score::text AS score_text, attempts, max_attempts, next_retry_at, \
         created_at, updated_at, claimed_at, completed_at FROM tasks WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(task_from_row(&row))
}

/// Backoff delay used after a failure, in seconds (pure function, tested).
///
/// 5s, 10s, 20s, … capped at 300s. The exponent is clamped to 6 because
/// 5 * 2^6 = 320 already exceeds the cap — without the clamp,
/// `2_i64.pow(n)` overflows for large `attempts` (debug builds panic).
pub fn backoff_seconds(attempts: i32) -> i64 {
    let exp = attempts.saturating_sub(1).max(0).min(6) as u32;
    (5_i64 * 2_i64.pow(exp)).min(300)
}

#[allow(dead_code)]
fn _unused_timeout() -> Duration {
    Duration::from_secs(30)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_fails_closed() {
        // Unset expected key: nothing matches, not even an empty value.
        assert!(!api_key_valid(&None, None));
        assert!(!api_key_valid(&None, Some("")));
        assert!(!api_key_valid(&None, Some("anything")));

        let expected = Some("test-key".to_string());
        // Missing header.
        assert!(!api_key_valid(&expected, None));
        // Wrong key, and a prefix of the right key.
        assert!(!api_key_valid(&expected, Some("wrong")));
        assert!(!api_key_valid(&expected, Some("test-ke")));
        assert!(!api_key_valid(&expected, Some("test-keyy")));
        // Right key.
        assert!(api_key_valid(&expected, Some("test-key")));
    }

    #[test]
    fn backoff_grows_exponentially_and_caps() {
        assert_eq!(backoff_seconds(1), 5);
        assert_eq!(backoff_seconds(2), 10);
        assert_eq!(backoff_seconds(3), 20);
        assert_eq!(backoff_seconds(7), 320.min(300));
        assert_eq!(backoff_seconds(100), 300);
    }
}
