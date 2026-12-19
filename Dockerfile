# This project does NOT deploy with Docker.
#
# Production is a Rust release binary shipped to the VPS as a plain systemd service:
#
#     ExecStart=/usr/local/bin/bws-exec teleuploader /opt/teleuploader/bin/teleuploader
#       -> exec /opt/teleuploader/dist/teleuploader
#
# The path is `./deploy.sh` (invoked as `--no-build` from deploy.yml), not this file.
# There is no container, no registry and no compose stack in the production path.
#
# WHY THIS FILE EXISTS AT ALL
#
# It is a working container build kept as a fallback if systemd is ever abandoned. A
# fallback that fails at `docker build` is not a fallback, it is a trap — so it is kept
# correct rather than deleted or left stale.
#
# IF YOU RE-ACTIVATE THIS, three things the systemd deploy does that a bare container
# does not, and which are why a container was never the production path:
#
#   1. Migrations. `teleuploader migrate` must run against the database BEFORE the service
#      starts. The binary selects on columns the journal introduces, so starting without
#      them crash-loops the unit. This image ships database/sql/ but never runs the
#      migrator — run it yourself, with the same environment the service gets.
#   2. APP_BASE_PATH. The dashboard is Inertia: the framework resolves public/,
#      resources/ and storage/ against this root. The launcher in the systemd deploy sets
#      it; a container must set it explicitly, or every page 404s while /health answers 200.
#   3. The S3 credential. `S3_ACCESS_KEY`/`S3_SECRET_KEY` seed the bootstrap
#      organization's key on first use; without them the S3 surface answers 403.

# ─── Build ────────────────────────────────────────────────────────────────────
# `rust:1-bookworm` rather than a pinned minor: Cargo.toml declares rust-version 1.99, and
# pinning an image tag that may not be published is how a fallback silently stops building.
# `--locked` is what actually pins the dependency graph.
FROM rust:1-bookworm AS builder

WORKDIR /usr/src/app

# Manifests first: this layer is cached until a lockfile changes, so a source edit does
# not re-resolve the dependency tree.
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY database ./database

# `--locked` refuses to update Cargo.lock, so the binary is built from exactly the
# dependency versions that were committed and tested.
RUN cargo build --release --locked

# ─── Dashboard ────────────────────────────────────────────────────────────────
# The Inertia pages build from the repo root: resources/js is the entry and Vite writes
# public/build. There is no nested web/ package any more.
FROM node:24-bookworm-slim AS web

WORKDIR /usr/src/app

# `ci` rather than `install`: it refuses to update the lockfile.
COPY package.json package-lock.json ./
RUN npm ci

COPY public ./public
COPY resources ./resources
COPY vite.config.ts tsconfig.json ./
RUN npm run build

# ─── Runtime ──────────────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runner

# `ca-certificates` is required, not cosmetic: the binary talks to api.telegram.org and to
# Google's token and JWKS endpoints over TLS, and without a trust store every outbound
# request fails.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /opt/teleuploader

COPY --from=builder /usr/src/app/target/release/teleuploader ./dist/teleuploader
COPY --from=builder /usr/src/app/database/sql ./dist/sql
# The built assets go to public/, which is where the framework looks — not to a sibling
# `web/` directory. `public/` is resolved against APP_BASE_PATH, so both must agree.
COPY --from=web /usr/src/app/public ./public

# The same launcher the systemd deploy writes, so the container and the unit start the
# service the same way. It sets APP_BASE_PATH because nothing else will: the framework
# resolves public/, resources/ and storage/ against it.
RUN printf '%s\n' \
    '#!/bin/sh' \
    'set -eu' \
    'export APP_BASE_PATH="${APP_BASE_PATH:-/opt/teleuploader}"' \
    'exec /opt/teleuploader/dist/teleuploader "$@"' \
    > /opt/teleuploader/dist/bin-teleuploader \
    && chmod +x /opt/teleuploader/dist/bin-teleuploader

# A non-root user, matching the unit's `User=teleuploader`.
RUN useradd --system --home /var/lib/teleuploader --shell /usr/sbin/nologin teleuploader \
    && mkdir -p /var/lib/teleuploader \
    && chown -R teleuploader:teleuploader /var/lib/teleuploader
USER teleuploader
WORKDIR /var/lib/teleuploader

EXPOSE 4000

# No HEALTHCHECK, deliberately. deploy.sh probes /health from the OUTSIDE on the port the
# running PID actually listens on, because the port is injected at run time; hardcoding it
# in an image is the assumption that broke once already (4189 -> 4000).
#
# Migrations are NOT run here. See point 1 above: run `teleuploader migrate --sql-dir
# /opt/teleuploader/dist/sql` before starting, or the service will crash-loop.
ENTRYPOINT ["/opt/teleuploader/dist/bin-teleuploader"]
