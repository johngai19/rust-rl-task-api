# API Reference — rust-rl-task-api

Base URL (local dev): `http://127.0.0.1:3000`. The same binary serves the
API and the static dashboard (`/`). All request/response bodies are JSON.
Errors are always `{ "error": "<message>" }` with the status below.

| Status | Meaning |
| ------ | ------- |
| `200` | OK |
| `201` | Created (`POST /tasks`) |
| `204` | No content (`DELETE /tasks/{id}`) |
| `400` | Validation error (empty title, bad status, `max_attempts` out of 1–10, …) |
| `404` | Task id not found |
| `409` | Conflict — queue empty on claim, task already completed, or claimed by another worker |
| `500` | Database error (message deliberately generic) |

## Health & readiness

### `GET /health`
Liveness probe — no database access.

```bash
curl -s http://127.0.0.1:3000/health
# {"status":"ok","service":"rust-rl-task-api"}
```

### `GET /ready`
Readiness probe — runs `SELECT 1` against Postgres; `500` when the DB is down.

```bash
curl -s http://127.0.0.1:3000/ready
# {"status":"ready","database":"ok"}
```

## Tasks

### Task object

```json
{
  "id": "9b2f…",
  "title": "GSM8K-style word problem #12",
  "kind": "math",
  "payload": {"expected_answer": "42", "required_fields": ["reasoning"]},
  "priority": 10,
  "status": "pending",
  "worker_id": null,
  "result": null,
  "score": null,
  "attempts": 0,
  "max_attempts": 3,
  "next_retry_at": null,
  "created_at": "2026-12-04T02:00:00Z",
  "updated_at": "2026-12-04T02:00:00Z",
  "claimed_at": null,
  "completed_at": null
}
```

`payload` is the task input **and** the evaluation spec: it may declare
`expected_answer`, `required_fields` and `ranges` (see
[Evaluation](#evaluation)). `score` is stored as `NUMERIC(5,2)`.

### `GET /tasks`
List tasks, highest priority first. Filters: `status`, `kind`. Pagination:
`limit` (default 50, clamped 1–200), `offset` (default 0).

```bash
curl -s "http://127.0.0.1:3000/tasks?status=pending&limit=10"
# {"tasks":[…],"total":3,"limit":10,"offset":0}
```

### `POST /tasks`
Create a task. `title` and `kind` are required; `payload` defaults to `{}`,
`priority` to `0`, `max_attempts` to `3` (1–10).

```bash
curl -s -X POST http://127.0.0.1:3000/tasks \
  -H 'Content-Type: application/json' \
  -d '{"title":"GSM8K-style word problem #12","kind":"math","priority":10,
       "payload":{"expected_answer":"42","required_fields":["reasoning"],
                  "ranges":{"confidence":{"min":0,"max":1}}}}'
# 201 + the task object (status "pending")
```

### `GET /tasks/{id}`

```bash
curl -s http://127.0.0.1:3000/tasks/9b2f…
```

### `PATCH /tasks/{id}`
Partial update of `title`, `kind`, `payload`, `priority`, `status`
(`status` must be one of `pending|claimed|running|completed|failed`).
Fields omitted are left unchanged.

```bash
curl -s -X PATCH http://127.0.0.1:3000/tasks/9b2f… \
  -H 'Content-Type: application/json' -d '{"priority": 20}'
```

### `DELETE /tasks/{id}`
Deletes the task; `204` with an empty body, `404` when unknown.

```bash
curl -s -o /dev/null -w '%{http_code}\n' -X DELETE http://127.0.0.1:3000/tasks/9b2f…
# 204
```

## Queue — claim / complete / fail / retry

### `POST /tasks/claim`
Claim the highest-priority pending task for a worker. Body:
`{"worker_id": "worker-1"}`. Returns the claimed task (`attempts`
incremented, `claimed_at` set) or `409 {"error":"no claimable task available"}`.

Concurrency: the claim runs in one transaction as
`SELECT … WHERE status='pending' AND (next_retry_at IS NULL OR next_retry_at
<= now()) ORDER BY priority DESC, created_at ASC LIMIT 1 FOR UPDATE SKIP
LOCKED`, and the flip to `claimed` happens in the same transaction. `FOR
UPDATE` locks the row; `SKIP LOCKED` makes concurrent claimants skip locked
rows instead of blocking — so N workers claiming at once each receive a
different task, and a task is never double-claimed.

```bash
curl -s -X POST http://127.0.0.1:3000/tasks/claim \
  -H 'Content-Type: application/json' -d '{"worker_id":"worker-1"}'
# 200 + the claimed task
```

### `POST /tasks/{id}/complete`
Submit a result and finish the task. Body:
`{"result": {…}, "worker_id": "worker-1"}` (optional). The result is scored
by the deterministic harness against the task payload rubric and the score
is stored on the task. `409` if already completed or claimed by another worker.

```bash
curl -s -X POST http://127.0.0.1:3000/tasks/9b2f…/complete \
  -H 'Content-Type: application/json' \
  -d '{"result":{"answer":"42","reasoning":"6 x 7","confidence":0.9},"worker_id":"worker-1"}'
# 200 + the task object with "status":"completed", "score":100.0
```

### `POST /tasks/{id}/fail`
Report a failure. Body: `{"error": "…", "worker_id": "worker-1"}` (both
optional). Retry policy — exponential backoff, capped at 300s:

| Attempts so far | Next state | Delay before re-claimable |
| --------------- | ---------- | ------------------------- |
| 1 | `pending` | 5s |
| 2 | `pending` | 10s |
| 3 | `pending` | 20s |
| … | `pending` | doubles, max 300s |
| ≥ `max_attempts` | `failed` (terminal) | — |

While waiting, the task is `pending` with `next_retry_at` set, so the claim
query skips it until the delay elapses.

```bash
curl -s -X POST http://127.0.0.1:3000/tasks/9b2f…/fail \
  -H 'Content-Type: application/json' -d '{"error":"worker crashed"}'
```

### `POST /tasks/{id}/retry`
Reset a `failed` (or stuck) task to `pending`: clears worker, result,
score, attempts and timestamps. `409` for completed tasks.

```bash
curl -s -X POST http://127.0.0.1:3000/tasks/9b2f…/retry
```

## Evaluation

### `POST /tasks/{id}/evaluate`
Score a candidate result against the task payload rubric **without changing
task state** — the same scoring `complete` applies. Body: `{"result": {…}}`.

```bash
curl -s -X POST http://127.0.0.1:3000/tasks/9b2f…/evaluate \
  -H 'Content-Type: application/json' \
  -d '{"result":{"answer":"43","reasoning":"guess"}}'
```

```json
{
  "task_id": "9b2f…",
  "score": 60.0,
  "passed": 3,
  "total": 4,
  "checks": [
    {"name": "result_is_object", "passed": true, "detail": "result is a JSON object", "weight": 1.0},
    {"name": "has_answer", "passed": true, "detail": "result contains an 'answer' field", "weight": 1.0},
    {"name": "score_in_range", "passed": true, "detail": "no 'score' field present; nothing to range-check", "weight": 1.0},
    {"name": "exact_match_answer", "passed": false, "detail": "expected \"42\", got \"43\"", "weight": 2.0}
  ]
}
```

The rubric (see `src/eval.rs`): generic checks always run (result is an
object, has an `answer`, numeric `score` field in [0, 100]); spec-declared
checks add `exact_match_answer` (weight 2), one check per
`required_fields` entry, and one `range:<field>` check per `ranges` entry
(all other checks weight 1).
Score = `100 * passed_weight / total_weight`, rounded to 2 decimals. No
randomness, no clock, no I/O — the same (spec, result) pair always yields
the same score and breakdown.

## Dashboard

`GET /` serves the static dashboard (`static/index.html`): create tasks,
claim as a worker, submit/evaluate results with the score breakdown, and
browse/filter the queue (auto-refresh every 5s). It calls the same API
above from the browser, same origin.
