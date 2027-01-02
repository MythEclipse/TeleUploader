# syntax=docker/dockerfile:1
# Runtime-only multi-arch image. release.yml stages the already built static musl
# binaries under amd64/teleuploader and arm64/teleuploader and adds the matching
# public/, resources/views/, and database/sql/. Rust and Node are not installed here.
FROM alpine:3.21 AS runtime

ARG TARGETARCH
ARG APP_VERSION=unknown
LABEL org.opencontainers.image.title="teleuploader" \
      org.opencontainers.image.version="${APP_VERSION}"

# curl/wget provide an HTTP health probe; CA roots support Telegram and Google TLS.
RUN apk add --no-cache ca-certificates curl \
    && addgroup -S teleuploader \
    && adduser -S -G teleuploader -h /var/lib/teleuploader -s /sbin/nologin teleuploader \
    && mkdir -p /var/lib/teleuploader \
    && chown -R teleuploader:teleuploader /var/lib/teleuploader

WORKDIR /opt/teleuploader
COPY --chmod=0755 ${TARGETARCH}/teleuploader /opt/teleuploader/dist/teleuploader
COPY database/sql /opt/teleuploader/dist/sql
COPY public /opt/teleuploader/public
COPY resources/views /opt/teleuploader/resources/views

# The Inertia runtime resolves public/, resources/ and storage/ against this path.
ENV APP_BASE_PATH=/opt/teleuploader \
    PORT=4000 \
    STATELESS_LINK_MAX_BYTES=1048576

RUN printf '%s\n' \
    '#!/bin/sh' \
    'set -eu' \
    'export APP_BASE_PATH="${APP_BASE_PATH:-/opt/teleuploader}"' \
    'exec /opt/teleuploader/dist/teleuploader "$@"' \
    > /opt/teleuploader/bin-teleuploader \
    && chmod 0755 /opt/teleuploader/bin-teleuploader

USER teleuploader
EXPOSE 4000
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["wget", "-q", "-O", "/dev/null", "http://127.0.0.1:4000/health"]

# Migrations are deliberately not run at boot. Apply them before starting the
# app, with its database environment: teleuploader migrate --sql-dir /opt/teleuploader/dist/sql
ENTRYPOINT ["/opt/teleuploader/bin-teleuploader"]
