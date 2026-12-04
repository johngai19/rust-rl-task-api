# Setup notes — amdbook (Windows 11 dev machine)

Exact commands used to provision this repo on amdbook, recorded so the
setup is reproducible. All commands run in `cmd.exe` over SSH.

## Rust toolchain

```cmd
winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements --silent
```

Result (2026-12-04): rustup 1.29.3 installed; it pulled the default
toolchain automatically — `cargo 1.100.1`, `rustc 1.100.1`,
`stable-x86_64-pc-windows-msvc`. New SSH sessions pick up
`%USERPROFILE%\.cargo\bin` on PATH (note: the profile here is
`C:\Users\weizy.AMDLAPTOP`, while the repo lives at
`C:\Users\weizy\portfolio\rust-rl-task-api`).

The MSVC toolchain needs a C linker, so Visual Studio Build Tools were
installed too:

```cmd
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-source-agreements --accept-package-agreements --silent --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive --norestart"
```

Note: winget returns while the workload install keeps running in the
background (`setup.exe` processes visible in `tasklist`); verify the
linker afterwards with
`dir /s /b "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\*\bin\Hostx64\x64\cl.exe"`.

## PostgreSQL 16 (user-level binaries, no admin installer)

The winget package `PostgreSQL.PostgreSQL.16` failed in this non-interactive
SSH session (installer exit code 1, no log, no files installed — the EDB
installer needs an interactive/elevated session to create its service).
Instead, the official EDB **binaries zip** is used — fully user-level,
no service, started on demand:

```cmd
mkdir C:\Users\weizy\pgsql
curl.exe -L --fail -o %TEMP%\pg-binaries.zip https://get.enterprisedb.com/postgresql/postgresql-16.16-2-windows-x64-binaries.zip
tar -xf %TEMP%\pg-binaries.zip -C C:\Users\weizy\pgsql
```

That yields `C:\Users\weizy\pgsql\pgsql\bin\{initdb,pg_ctl,psql}.exe`.

Initialise and start (once per machine; data dir
`C:\Users\weizy.AMDLAPTOP\pgsql-data` — the SSH user's real profile, not
`C:\Users\weizy`, which is a different profile whose inherited ACLs make
initdb's permission-tightening step fail with "Permission denied"):

```cmd
set PGBIN=C:\Users\weizy\pgsql\pgsql\bin
%PGBIN%\initdb.exe -D C:\Users\weizy.AMDLAPTOP\pgsql-data -U postgres --auth=trust --encoding=UTF8 --locale=C
%PGBIN%\pg_ctl.exe -D C:\Users\weizy.AMDLAPTOP\pgsql-data -l C:\Users\weizy.AMDLAPTOP\pgsql-data\server.log start
```

(`--locale=C --encoding=UTF8`: the machine default locale
`Chinese (Simplified)_China.936` has no text-search configuration, so
plain initdb aborts. The server log is `server.log` inside the data dir.)

Then create the app role/database and set the dev password (password fed
via stdin, never on the command line):

```cmd
%PGBIN%\psql.exe -U postgres -h 127.0.0.1 -f scripts/setup-db.sql
```

Stop with `%PGBIN%\pg_ctl.exe -D C:\Users\weizy.AMDLAPTOP\pgsql-data stop`.
Session-bound `pg_ctl start` dies when the SSH session ends. Persistent
start: a scheduled task `PostgresDev` (see FINISH-RECEIPT.md).

## App

```cmd
cd /d C:\Users\weizy\portfolio\rust-rl-task-api
copy .env.example .env
cargo test
cargo run
:: API + dashboard: http://127.0.0.1:3000
```
