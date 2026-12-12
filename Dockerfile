# ==========================================
# Stage 1: Builder (Rust Stable)
# ==========================================
FROM rust:1-bookworm AS builder

WORKDIR /app

# Salin manifest & konfigurasi Askama terlebih dahulu untuk caching layer
COPY Cargo.toml askama.toml ./
COPY migrations ./migrations
COPY src ./src

RUN cargo build --release

# ==========================================
# Stage 2: Runtime Minimal (Debian Slim)
# ==========================================
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 10001 appuser

WORKDIR /app

COPY --from=builder /app/target/release/pengamat-jakarta /app/pengamat-jakarta
COPY static ./static
COPY seed ./seed

RUN mkdir -p /app/tmp_uploads && chown -R appuser:appuser /app

USER appuser

ENV APP_HOST=0.0.0.0 \
    APP_PORT=8080 \
    RUST_LOG=pengamat_jakarta=info,tower_http=info,sqlx=warn

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=5s --retries=5 \
  CMD curl -fsS http://127.0.0.1:8080/health || exit 1

CMD ["/app/pengamat-jakarta", "serve"]
