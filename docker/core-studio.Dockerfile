# syntax=docker/dockerfile:1
# Workspace-local image for the Core Studio example.
#
# Build from the repository root so the workspace path dependencies resolve:
#   docker build -f docker/core-studio.Dockerfile -t iron-core-studio .
#
# This image is the CI container check. `iron deploy:init` still writes an
# app-local Dockerfile for standalone generated apps; those apps need vendored
# or published dependencies because their build context is the app folder.

FROM rust:1.89-bookworm AS builder
WORKDIR /build
COPY . .
RUN cargo build --release -p core-studio --locked

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
RUN mkdir -p /app/db
COPY --from=builder /build/target/release/core-studio /usr/local/bin/core-studio
ENV HOST=0.0.0.0 \
    PORT=3000 \
    IRON_ENV=production \
    IRON_CORE_DATA=/app/db/core.json
EXPOSE 3000
VOLUME ["/app/db"]
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:3000/health || exit 1
CMD ["core-studio"]
