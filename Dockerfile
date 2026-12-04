# syntax=docker/dockerfile:1
# Multi-stage build for rust-rl-task-api.
# No live database is needed at build time: all SQL uses sqlx::query
# (runtime-checked), and migrations are embedded with sqlx::migrate!.

FROM rust:1.89-bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
COPY static ./static

RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libssl3 \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app

COPY --from=builder /app/target/release/rust-rl-task-api ./rust-rl-task-api
COPY --from=builder /app/migrations ./migrations
COPY --from=builder /app/static ./static

# Non-root runtime user; data dir / DB live outside the image.
RUN useradd -m appuser && chown -R appuser:appuser /app
USER appuser

ENV HOST=0.0.0.0
ENV PORT=3000
EXPOSE 3000

CMD ["./rust-rl-task-api"]
