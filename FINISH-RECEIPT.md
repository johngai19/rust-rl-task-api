# FINISH-RECEIPT

Date: 2026-12-04, host amdbook.

## (a) Postgres persistence
- Method: scheduled task `PostgresDev` (schtasks.exe /create, trigger ONLOGON, user weizy, interactive token).
  Action: `pg_ctl.exe start -D C:\Users\weizy.AMDLAPTOP\pgsql-data -l ...\pgsql-data\server.log`.
- Started via `schtasks /run /tn PostgresDev`. schtasks.exe was NOT refused.
- It took roughly 90 s to accept connections. Log shows a "sharing violation" on server.log (pg_ctl and postgres both held it open) during recovery. It cleared on its own. A later start may want a separate log file.
- pg_isready: `127.0.0.1:5432 - accepting connections`.
- Survival: postgres.exe processes (PIDs 10352, 13660, ...) run in session 1 as children of Task Scheduler, not of my SSH session. A fresh PowerShell call still gets "accepting connections". I could NOT end the session that ran the commands and re-check, so true survival-after-logout is unproven. The ONLOGON trigger covers reboot and re-logon (not tested).

## (b) cargo test (full suite, against the running Postgres)
- unit (lib): 6 passed, 0 failed
- main.rs: 0 tests
- integration (full_task_lifecycle): 1 passed, 0 failed
- doc-tests: 0
- Total: 7 passed, 0 failed. Run twice, both green (second time after the route fix).

## (c) API
- Port 127.0.0.1:3000, PID 16872 (session 1), binary target\debug\rust-rl-task-api.exe.
- Start method: scheduled task `RustRlApi` (ONLOGON, user weizy) running scripts\run-api-persistent.cmd, which logs to C:\Users\weizy.AMDLAPTOP\api.log. The log is outside the repo because the task could not create api.log inside the repo (first run exited with code 1).
- Same survival caveat as Postgres: a fresh call answers 200 on /health, but I did not end the starting session.
- Bug found and fixed: the API panicked at startup (`Path segments must not start with ':'`, axum 0.8). The "cargo test green" result did not catch it. Fixed in src/lib.rs by changing `/tasks/:id...` to `/tasks/{id}...`. Rebuilt OK.

## (d) curl transcripts
    $ curl http://127.0.0.1:3000/health
    {"service":"rust-rl-task-api","status":"ok"}
    [HTTP 200]
    
    $ curl -X POST http://127.0.0.1:3000/tasks -H Content-Type: application/json -d {"title":"receipt-demo","kind":"qa","priority":9,"payload":{"expected_answer":42,"required_fields":["answer"]}}
    {"id":"fa87739f-7214-4978-960c-e2b65b5e0361","title":"receipt-demo","kind":"qa","payload":{"expected_answer":42,"required_fields":["answer"]},"priority":9,"status":"pending","worker_id":null,"result":null,"score":null,"attempts":0,"max_attempts":3,"next_retry_at":null,"created_at":"2026-12-04T03:03:03.987510Z","updated_at":"2026-12-04T03:03:03.987510Z","claimed_at":null,"completed_at":null}
    [HTTP 201]
    
    $ curl http://127.0.0.1:3000/tasks
    {"limit":50,"offset":0,"tasks":[{"attempts":0,"claimed_at":null,"completed_at":null,"created_at":"2026-12-04T03:03:03.987510Z","id":"fa87739f-7214-4978-960c-e2b65b5e0361","kind":"qa","max_attempts":3,"next_retry_at":null,"payload":{"expected_answer":42,"required_fields":["answer"]},"priority":9,"result":null,"score":null,"status":"pending","title":"receipt-demo","updated_at":"2026-12-04T03:03:03.987510Z","worker_id":null}],"total":1}
    [HTTP 200]
    
    $ curl -X POST http://127.0.0.1:3000/tasks/claim -H Content-Type: application/json -d {"worker_id":"w1"}
    {"id":"fa87739f-7214-4978-960c-e2b65b5e0361","title":"receipt-demo","kind":"qa","payload":{"expected_answer":42,"required_fields":["answer"]},"priority":9,"status":"claimed","worker_id":"w1","result":null,"score":null,"attempts":1,"max_attempts":3,"next_retry_at":null,"created_at":"2026-12-04T03:03:03.987510Z","updated_at":"2026-12-04T03:03:04.093358Z","claimed_at":"2026-12-04T03:03:04.093358Z","completed_at":null}
    [HTTP 200]
    
    $ curl -X POST http://127.0.0.1:3000/tasks/fa87739f-7214-4978-960c-e2b65b5e0361/complete -H Content-Type: application/json -d {"worker_id":"w1","result":{"answer":42}}
    {"id":"fa87739f-7214-4978-960c-e2b65b5e0361","title":"receipt-demo","kind":"qa","payload":{"expected_answer":42,"required_fields":["answer"]},"priority":9,"status":"completed","worker_id":"w1","result":{"answer":42},"score":100.0,"attempts":1,"max_attempts":3,"next_retry_at":null,"created_at":"2026-12-04T03:03:03.987510Z","updated_at":"2026-12-04T03:03:08.046512Z","claimed_at":"2026-12-04T03:03:04.093358Z","completed_at":"2026-12-04T03:03:08.046512Z"}
    [HTTP 200]
    
    $ curl -o /dev/null http://127.0.0.1:3000/
    
    [HTTP 200]
    

(The task payload was used as the rubric. Completing with {"answer":42} scored 100.0, so the evaluation ran in complete_task. I did not call /evaluate separately.)

## (e) Dashboard
GET / -> HTTP 200, HTML "rust-rl-task-api — Task Queue Dashboard".

## (f) Open / unverified
- Survival after the starting session ends is not proven (see above). Reboot/logon trigger not tested.
- Tasks run only after logon (ONLOGON), not at boot. The tasks were created without admin and are not services.
- The API runs the debug build; no release build.
- Leftover demo task "receipt-demo" in rust_rl_task_api DB.
- schtasks reports Status "Ready" for RustRlApi because the .cmd wrapper stays up only via the child process. The process is alive (PID 16872).
