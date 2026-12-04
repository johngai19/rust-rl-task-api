@echo off
REM run-dev.cmd — start the API + dashboard in dev mode (run from repo root).
REM Requires: cargo on PATH, Postgres running, DATABASE_URL set (or .env present).
REM Migrations run automatically on startup.
setlocal
if not defined DATABASE_URL set DATABASE_URL=postgres://rust_rl:dev-only-password@127.0.0.1:5432/rust_rl_task_api
if not defined PORT set PORT=3000
if not defined RUST_LOG set RUST_LOG=rust_rl_task_api=info,tower_http=info
echo Starting rust-rl-task-api on http://127.0.0.1:%PORT% ...
cargo run
