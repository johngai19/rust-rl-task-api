//! Binary entry point: connect to Postgres, run migrations, then serve
//! the Axum API and the static dashboard on a single port.
//!
//! Configuration (environment variables, see `.env.example`):
//! * `DATABASE_URL` (required) — e.g.
//!   `postgres://rust_rl:<password>@localhost:5432/rust_rl_task_api`
//! * `API_KEY` (optional but required for writes) — shared demo key checked
//!   against the `X-Api-Key` header on every mutating route. When unset,
//!   writes are rejected with 401 and a warning is logged at startup; reads
//!   and the dashboard stay public.
//! * `HOST` (default `127.0.0.1`), `PORT` (default `3000`)
//! * `RUST_LOG` (default `rust_rl_task_api=info,tower_http=info`)
//!
//! Run from the project root so the static dashboard (`static/`, served
//! by `ServeDir` with a relative path in `lib.rs`) resolves.

use std::net::SocketAddr;

use rust_rl_task_api::{build_app, AppState};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    // Load `.env` when present; real environment variables win.
    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "rust_rl_task_api=info,tower_http=info".into()
            }),
        )
        .with(tracing_subscriber::fmt::layer().json())
        .init();

    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            eprintln!("error: DATABASE_URL is not set (see .env.example)");
            std::process::exit(1);
        }
    };
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);

    // Shared demo key for the mutating routes. Empty or unset means no key
    // is configured; the middleware then rejects every write (fail closed).
    let api_key = std::env::var("API_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if api_key.is_none() {
        tracing::warn!(
            "API_KEY is not set — all mutating endpoints will return 401; reads stay public"
        );
    }

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await
        .unwrap_or_else(|e| {
            eprintln!("error: could not connect to Postgres at DATABASE_URL: {e}");
            std::process::exit(1);
        });

    // Embedded migrations in `migrations/` run on every start; sqlx tracks
    // applied versions in `_sqlx_migrations`, so re-runs are no-ops.
    if let Err(e) = sqlx::migrate!("./migrations").run(&pool).await {
        eprintln!("error: database migrations failed: {e}");
        std::process::exit(1);
    }

    let app = build_app(AppState { pool, api_key });

    let addr: SocketAddr = format!("{host}:{port}").parse().unwrap_or_else(|e| {
        eprintln!("error: invalid HOST/PORT ({host}:{port}): {e}");
        std::process::exit(1);
    });
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| {
            eprintln!("error: could not bind {addr}: {e}");
            std::process::exit(1);
        });

    tracing::info!(%addr, "rust-rl-task-api listening (API + dashboard on one port)");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .unwrap_or_else(|e| {
            eprintln!("error: server failed: {e}");
            std::process::exit(1);
        });
}

/// Wait for Ctrl+C (and SIGTERM on Unix), then let axum drain in-flight
/// requests before exiting.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received; draining in-flight requests");
}
