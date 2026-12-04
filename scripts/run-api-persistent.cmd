@echo off
REM run-api-persistent.cmd — run the already-built API, logging to api.log
REM in the repo root. Build first with: cargo build
REM (Run from anywhere; paths are relative to this repo.)
cd /d "%~dp0.."
echo start %DATE% %TIME% >> api.log
target\debug\rust-rl-task-api.exe >> api.log 2>&1
