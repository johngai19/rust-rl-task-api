-- seed.sql — demo tasks (run after migrations, e.g. after `cargo run` once,
-- or against an empty DB; the app creates the table on startup).
-- Run:
--   psql "postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api" -f scripts/seed.sql

INSERT INTO tasks (title, kind, payload, priority) VALUES
  ('GSM8K-style word problem #12', 'math',
   '{"expected_answer": "42", "required_fields": ["reasoning"], "ranges": {"confidence": {"min": 0, "max": 1}}}'::jsonb,
   10),
  ('Summarise the paragraph in one sentence', 'summarisation',
   '{"required_fields": ["summary"], "ranges": {"summary_length": {"min": 20, "max": 200}}}'::jsonb,
   5),
  ('Classify the review as positive or negative', 'classification',
   '{"expected_answer": "positive", "required_fields": ["label"]}'::jsonb,
   5),
  ('Translate "good morning" to French', 'translation',
   '{"expected_answer": "bonjour"}'::jsonb,
   1);
