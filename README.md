# rust-rl-task-api

A Rust backend API (Axum + Tokio + Postgres) for a **training-task queue
with a deterministic evaluation harness** — the kind of service that sits
behind RL training runs: workers pull tasks, submit results, and every
result is scored against a declared rubric, reproducibly.

Built as a portfolio piece for a Rust backend / RL training-environments
role: small enough to read in one sitting, real enough to run — Postgres
backing, concurrent-safe claiming, retry backoff, and a live dashboard.

## What it does

- **Task CRUD** — create, list (filter by status/kind, paginated), get,
  patch, delete.
- **Worker queue** — `POST /tasks/claim` hands out the highest-priority
  pending task. The claim is atomic: one transaction,
  `SELECT … FOR UPDATE SKIP LOCKED`, so concurrent workers never receive
  the same task and never block each other.
- **Lifecycle with backoff** — `complete` scores the result and stores it;
  `fail` re-queues with exponential backoff (5s → 10s → 20s …, capped at
  300s) and marks the task terminally `failed` after `max_attempts`;
  `retry` resets a failed task.
- **Deterministic evaluation** — the task `payload` doubles as the rubric
  (`expected_answer`, `required_fields`, `ranges`). `POST /tasks/:id/evaluate`
  scores a candidate result without changing state; `complete` applies the
  same scoring. Same (spec, result) → same score, every time: no
  randomness, no clock, no I/O. Five unit tests pin the harness.
- **Health/readiness** — `GET /health` (liveness, no DB) and `GET /ready`
  (`SELECT 1` against Postgres).
- **Dashboard** — the same binary serves a static UI at `/` for creating
  tasks, claiming as a worker, and inspecting score breakdowns.

Full endpoint contract with curl examples: [`docs/API.md`](docs/API.md).

## Architecture

```
                    ┌─────────────────────┐
  browser ─────────►│  static dashboard   │
  workers ─────────►│  Axum 0.8 / Tokio   │──► Postgres 16
  curl    ─────────►│  src/lib.rs (routes │    tasks table
                    │   + queue logic)    │    _sqlx_migrations
                    │  src/eval.rs        │
                    │  src/main.rs (boot, │
                    │   migrations,       │
                    │   graceful shutdown)│
                    └─────────────────────┘
```

Design decisions worth noting:

- **Claim correctness over throughput.** `FOR UPDATE SKIP LOCKED` is the
  standard Postgres pattern for a work queue; the status flip happens in
  the same transaction as the select, so "claimed by exactly one worker or
  still pending" is guaranteed by the database, not by application code.
- **Scores as `NUMERIC(5,2)`.** Exact decimal storage, no float drift; the
  API selects `score::text` and parses it back to `f64`.
- **Evaluation is a pure function.** `evaluate(spec, result)` in
  `src/eval.rs` takes two JSON values and returns a score plus a
  per-check breakdown — trivially unit-testable, and the same code path
  serves both `evaluate` and `complete`, so the previewed score is the
  stored score.
- **No compile-time DB dependency.** All SQL goes through `sqlx::query`
  (runtime-checked), not `query!` macros, so `cargo build` needs no live
  database. Migrations run at startup via `sqlx::migrate!` and are
  tracked in `_sqlx_migrations`.
- **One binary, one port.** The dashboard is served as a fallback
  `ServeDir`, so the demo is a single `cargo run` — no separate frontend
  server, no CORS juggling in dev (permissive CORS is still enabled for
  API consumers on other origins).

## Run locally (Windows dev machine)

Prerequisites: Rust stable (MSVC toolchain + Visual Studio Build Tools
for the linker) and PostgreSQL 16. On this machine both were installed
with winget / the official EDB binaries — see
[`scripts/setup-notes.md`](scripts/setup-notes.md) for the exact commands.

```cmd
:: 1. Create the database + user (once)
psql -U postgres -h 127.0.0.1 -f scripts/setup-db.sql

:: 2. Configure (copy and edit if needed)
copy .env.example .env

:: 3. Build, test, run — migrations run automatically on startup
cargo test
cargo run
:: API + dashboard at http://127.0.0.1:3000
```

Environment variables (see `.env.example`):

| Variable | Default | Meaning |
| -------- | ------- | ------- |
| `DATABASE_URL` | — (required) | e.g. `postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api` |
| `HOST` | `127.0.0.1` | Bind address |
| `PORT` | `3000` | Bind port |
| `RUST_LOG` | `rust_rl_task_api=info,tower_http=info` | Log filter |

Seed demo data (optional):

```cmd
psql "postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api" -f scripts/seed.sql
```

### Docker

```bash
docker compose up --build
# API + dashboard at http://127.0.0.1:3000, Postgres on 127.0.0.1:5432
```

The compose file starts Postgres 16 with a healthcheck; the API waits for
a healthy database, runs migrations on startup, and serves on `:3000`.

## Tests

```cmd
cargo test            :: unit tests only (eval harness + backoff) — no DB needed
```

Integration tests (`tests/integration.rs`) exercise the real HTTP routes
against a live database via `DATABASE_URL`; they skip gracefully when it
is unset:

```cmd
set DATABASE_URL=postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api_test
cargo test
```

## Project layout

```
Cargo.toml            Axum 0.8, Tokio, sqlx (Postgres/rustls), serde, tower-http
src/main.rs           Boot: env, tracing, pool, migrations, serve + graceful shutdown
src/lib.rs            Routes, handlers, claim/backoff logic, error mapping (1 test)
src/eval.rs           Deterministic evaluation harness (5 tests)
migrations/           0001_create_tasks.sql
static/               Dashboard: index.html, app.js, styles.css (vanilla JS, no build)
tests/integration.rs  HTTP-level tests against a live DB (skips without DATABASE_URL)
docs/API.md           Full endpoint reference with curl examples
scripts/              setup-db.sql, seed.sql, run-dev.cmd, setup-notes.md
Dockerfile            Multi-stage build (rust:bookworm → debian-slim)
docker-compose.yml    api + postgres:16
```

## What I would do next

- Auth: per-worker API keys and a `claimed_by` ownership check that is
  enforced (today `worker_id` is advisory and `complete`/`fail` only check
  it when supplied).
- Observability: Prometheus metrics (claim latency, queue depth by status,
  evaluation score histogram) and structured request ids.
- A `running` heartbeat: workers renew a lease while a task runs, so a
  crashed worker's task is re-queued after a lease timeout instead of
  sitting `claimed` forever.
- Fairness: per-`kind` claim endpoints and priority aging so low-priority
  tasks cannot starve.
