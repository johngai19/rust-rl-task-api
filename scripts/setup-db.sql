-- setup-db.sql — create the app role + database (run once as superuser).
-- Run: psql -U postgres -h 127.0.0.1 -f scripts/setup-db.sql
-- The password below is a demo placeholder; set your own value for any
-- shared environment and update DATABASE_URL in .env to match.

DO $$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'rust_rl') THEN
    CREATE ROLE rust_rl LOGIN PASSWORD 'change-me';
  END IF;
END
$$;

SELECT 'CREATE DATABASE rust_rl_task_api OWNER rust_rl'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'rust_rl_task_api')\gexec

SELECT 'CREATE DATABASE rust_rl_task_api_test OWNER rust_rl'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'rust_rl_task_api_test')\gexec
