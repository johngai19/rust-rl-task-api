-- 0001_create_tasks.sql — the single `tasks` table backing the queue.
--
-- Design notes (kept in sync with src/lib.rs):
-- * `payload` doubles as the evaluation spec: it may declare
--   `expected_answer`, `required_fields` and `ranges` (see src/eval.rs).
-- * `score` is NUMERIC(5,2) — exact decimal storage, no float drift.
--   The API selects it as `score::text` and parses it back to f64.
-- * `status` is constrained to the five lifecycle states the API knows.
-- * `max_attempts` is 1..=10, matching the API's create-task validation.
-- * `gen_random_uuid()` is built into Postgres 13+, no extension needed.

CREATE TABLE IF NOT EXISTS tasks (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    title         TEXT NOT NULL,
    kind          TEXT NOT NULL,
    payload       JSONB NOT NULL DEFAULT '{}'::jsonb,
    priority      INTEGER NOT NULL DEFAULT 0,
    status        TEXT NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending', 'claimed', 'running', 'completed', 'failed')),
    worker_id     TEXT,
    result        JSONB,
    score         NUMERIC(5, 2),
    attempts      INTEGER NOT NULL DEFAULT 0,
    max_attempts  INTEGER NOT NULL DEFAULT 3
                  CHECK (max_attempts BETWEEN 1 AND 10),
    next_retry_at TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_at    TIMESTAMPTZ,
    completed_at  TIMESTAMPTZ
);

-- The claim query (`WHERE status = 'pending' ... ORDER BY priority DESC,
-- created_at ASC ... FOR UPDATE SKIP LOCKED`) reads exactly this shape.
CREATE INDEX IF NOT EXISTS idx_tasks_claim_queue
    ON tasks (priority DESC, created_at ASC)
    WHERE status = 'pending';

-- Filters used by GET /tasks?status=...&kind=...
CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks (status);
CREATE INDEX IF NOT EXISTS idx_tasks_kind ON tasks (kind);
