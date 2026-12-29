# ==============================================================================
# Keepio — Universal Multi-Arch Dockerfile (linux/amd64 & linux/arm64)
# ==============================================================================

# Global build arguments used in FROM instructions must be declared before the first FROM
ARG RUST_IMAGE=rust:1-slim-bookworm

# ------------------------------------------------------------------------------
# Stage 1: Frontend Web UI (React + TypeScript + Vite + Tailwind CSS)
# ------------------------------------------------------------------------------
FROM node:22-alpine AS frontend-builder

WORKDIR /build/frontend

COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci

COPY frontend/ ./
RUN npm run build

# ------------------------------------------------------------------------------
# Stage 2: Backend Core Engine (Rust + Axum + SQLite WAL bundled)
# ------------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS backend-builder

RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build/backend

# Cache Cargo dependency compilation independently from application source changes
COPY backend/Cargo.toml backend/Cargo.lock ./
RUN mkdir -p src \
    && echo "fn main() {}" > src/main.rs \
    && echo "" > src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/keepio-backend* target/release/deps/keepio_backend* target/release/deps/libkeepio_backend* target/release/.fingerprint/keepio-backend*

# Build real application binary (touch ensures Cargo never reuses dummy mtimes)
COPY backend/src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

# ------------------------------------------------------------------------------
# Stage 3: Minimal Runtime Image (Debian Bookworm Slim + gosu PUID/PGID)
# ------------------------------------------------------------------------------
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl gosu tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /app/static /data /data/thumbnails /mnt

COPY --from=backend-builder /build/backend/target/release/keepio-backend /usr/local/bin/keepio
COPY --from=frontend-builder /build/frontend/dist /app/static
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh

# Normalize line endings in case the image is built from a Windows checkout
RUN sed -i 's/\r$//' /usr/local/bin/docker-entrypoint.sh \
    && chmod +x /usr/local/bin/docker-entrypoint.sh /usr/local/bin/keepio

ENV KEEPIO_BIND_ADDR="0.0.0.0:8080" \
    KEEPIO_DB_PATH="/data/keepio.db" \
    KEEPIO_BROWSE_ROOT="/mnt" \
    KEEPIO_STATIC_DIR="/app/static" \
    KEEPIO_RUNTIME_MODE="docker" \
    PUID="1000" \
    PGID="1000" \
    TZ="UTC"

EXPOSE 8080

VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/v1/health || exit 1

ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
CMD ["/usr/local/bin/keepio"]
