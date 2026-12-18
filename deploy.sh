#!/bin/bash
# ─── TeleUploader Deploy Script ──────────────────────────────────────────────
# Ships the Rust release binary and the dashboard bundle to the VPS as a plain
# systemd deploy.
#
# There is no Nix on orangevps anymore (`ls /nix` → No such file or directory),
# so the old store-based deploy chain (`nix build` → push store path → activate
# profile) could never work — every run died on the push with
# `error: cannot connect`. The unit itself was
# already migrated by hand:
#
#     ExecStart=/usr/local/bin/bws-exec teleuploader /opt/teleuploader/bin/teleuploader
#       → cd /var/lib/teleuploader
#       → exec /opt/teleuploader/dist/teleuploader
#
# So a deploy is only: build dist, ship it, install it under
# /opt/teleuploader/dist, apply pending database migrations, `systemctl restart
# teleuploader`, then prove that /health answers on the port the service's own PID is
# listening on.
#
# ROLLBACK SEMANTICS — there are two windows, and the boundary matters.
#
#   BEFORE migrations:  a failure reverts the whole bundle to the previous release.
#                      Safe, because the database was never touched, so the old binary
#                      provably still matches the old schema.
#
#   AFTER  migrations:  a failure HARD STOPS. The bundle is NOT reverted.
#
# Migrations are not reversible. 0002 sets buckets.organization_id NOT NULL with no
# default and drops the global buckets_name_key, so a pre-P3a binary's
# `INSERT INTO buckets (id, name)` fails outright (reproduced against a real
# database). Reverting the binary onto a migrated schema would not restore service —
# it would replace a loud deploy failure with a service that cannot serve a request.
# A `pg_dump`-based schema rollback was considered and rejected: it would silently
# discard data the moment a future migration turns destructive. The deploy stops and
# a human decides instead.
#
# Migrations. The SQL folder is data, not code, so it is shipped alongside the binary;
# `teleuploader migrate` is then run AFTER the install and BEFORE the
# restart. That ordering is load-bearing and is asserted in
# before this script existed nothing applied migrations at all —
# not at boot (removed in P2a) and not during deploy (never existed) — so a build
# carrying 0001-0003 would have left production on the pre-P3a schema.
# `cargo test` reproduces the whole
# path against a scratch database and is wired into CI as its own job against a real
# PostgreSQL service.
#
# The dashboard. Inertia renders the pages and Vite builds them into `public/build/`,
# which the framework serves as static files from `public/`. It ships the same way sql/
# does: as a NAMED SUBDIRECTORY (`$STAGE/public` → `$DIST_DIR/public`), installed whole
# and rolled back whole.
# It is BUILT by CI, not here — this script is invoked as `./deploy.sh --no-build` from
# deploy.yml, so the `if $DO_BUILD` block below never runs on the only path that reaches
# production. Both the --check list and the remote preflight name the sentinel FILE
# `public/build/manifest.json`, never the directory, because `[ -e dir ]` is true for an
# empty directory and a failed vite build leaves exactly that. The manifest is Vite's own
# entry table: without it the page template cannot resolve a single asset.
#
# Prerequisites:
#   - SSH access to the VPS
#   - cargo + Node on this machine (for the build step)
#
# Usage:
#   ./deploy.sh                          # build + deploy
#   ./deploy.sh --no-build               # ship the existing dist/
#   ./deploy.sh --help                   # show this message
#   ./deploy.sh --check                  # dry-run: show vars and exit
#
# Required env in CI (Gitea Actions secrets / GitHub Actions secrets):
#   VPS_HOST              — VPS IP/hostname
#   VPS_USER              — SSH user
#   VPS_SSH_KEY           — path to SSH private key file
#
# Local defaults:
#   VPS_HOST              — 45.127.35.244
#   VPS_USER              — root
#   VPS_SSH_KEY           — ~/.ssh/id_ed25519
#
# Optional:
#   DEPLOY_DIR            — app dir on VPS (default: /opt/teleuploader)
#   UNIT                  — systemd unit to restart (default: teleuploader)
#   HEALTH_PATH           — HTTP path to probe (default: /health)
#   MIGRATION_APP         — Bitwarden Secrets app supplying the migration's env
#                            (default: teleuploader, same as the unit's ExecStart)
# ──────────────────────────────────────────────────────────────────────────────

set -eu

# ── Config ────────────────────────────────────────────────────────────────────
APP_NAME="teleuploader"
DEPLOY_DIR="${DEPLOY_DIR:-/opt/${APP_NAME}}"
UNIT="${UNIT:-${APP_NAME}}"
HEALTH_PATH="${HEALTH_PATH:-/health}"
# Bitwarden Secrets app whose entries supply DATABASE_URL/BOT_TOKENS/... to the
# migration run. Must match the `teleuploader` app in the unit's ExecStart, since
# the binary refuses to start without those variables.
MIGRATION_APP="${MIGRATION_APP:-${APP_NAME}}"

# ── Parse args ────────────────────────────────────────────────────────────────
DO_BUILD=true
DO_CHECK=false

for arg in "$@"; do
  case "$arg" in
    --help|-h)
      sed -n '2,/^$/ s/^# //p' "$0"
      exit 0
      ;;
    --no-build)    DO_BUILD=false ;;
    --check)       DO_CHECK=true ;;
  esac
done

# ── Default credentials ───────────────────────────────────────────────────────
# Local defaults for this project. CI-provided environment variables take precedence.
: "${VPS_HOST:=45.127.35.244}"
: "${VPS_USER:=root}"
: "${VPS_SSH_KEY:=${HOME}/.ssh/id_ed25519}"

# ── Check mode ────────────────────────────────────────────────────────────────
if $DO_CHECK; then
  echo "=== Config ==="
  echo "App name:     $APP_NAME"
  echo "Deploy dir:   $DEPLOY_DIR"
  echo "Unit:         $UNIT"
  echo "Health path:  $HEALTH_PATH"
  echo ""
  echo "=== Credentials ==="
  echo "VPS_HOST:     ${VPS_HOST:-<not set>}"
  echo "VPS_USER:     ${VPS_USER:-<not set>}"
  echo "VPS_SSH_KEY:  ${VPS_SSH_KEY:+<set (${#VPS_SSH_KEY} chars)>}"
  echo ""
  echo "=== Files to deploy ==="
  # schema.sql was listed here but never shipped and has not run at boot since P2a
  # (the boot-time auto-migration was removed in the same commit that introduced
  # in the old deploy), so the entry asserted a deployment step that did not exist. The
  # migrations now travel as database/sql/, which the migrator actually reads.
  #
  # The dashboard entry names public/build/manifest.json, a SENTINEL FILE — never the
  # bare `public/build` directory. `[ -e dir ]` is true for an EMPTY directory, so a
  # failed or never-run `vite build` would report green here and scp would ship an
  # empty folder, which serves a page whose assets all 404.
  # Same convention as database/sql/0001_baseline.sql.
  #
  # Every path here is repo-root-relative and fully qualified. P1 moved the API
  # build output to a subdirectory while this script still read the root dist/, and
  # the root leftover was shipped in total silence.
  # package.json and its lockfile were listed here but never shipped anywhere: the
  # deployed artefact is the binary plus sql/ plus public/, and the VPS runs a
  # pre-bundled file. Asserting them here said "these ship" about two files that
  # do not. (The version those files carry is now baked into the bundle at build
  # time by scripts/build.mjs, so /health no longer depends on a manifest on disk.)
  for f in target/release/teleuploader database/sql/0001_baseline.sql public/build/manifest.json resources/views/app.html; do
    [ -e "$f" ] && echo "  ✓ $f" || echo "  ✗ $f (missing)"
  done
  echo ""
  echo "=== Migration ==="
  echo "Migrations app: $MIGRATION_APP (bws-exec supplies DATABASE_URL et al)"
  echo "Runs: after install, before systemctl restart"
  echo "Rollback: automatic BEFORE migrations; HARD STOP after (migrations are not"
  echo "         reversible — a pre-P3a binary cannot read the P3a schema)"
  exit 0
fi

# ── Helpers ───────────────────────────────────────────────────────────────────
log()  { echo "→ $*"; }
ok()   { echo "✓ $*"; }
die()  { echo "✗ $*"; exit 1; }

# ── Validate ──────────────────────────────────────────────────────────────────
: "${VPS_HOST:?VPS_HOST resolved to empty}"
: "${VPS_USER:?VPS_USER resolved to empty}"
: "${VPS_SSH_KEY:?VPS_SSH_KEY resolved to empty}"
[ -f "$VPS_SSH_KEY" ] || die "SSH key not found at $VPS_SSH_KEY"

SSH_DEST="${VPS_USER}@${VPS_HOST}"
SSH_OPTS="-i $VPS_SSH_KEY -o StrictHostKeyChecking=accept-new -o BatchMode=yes"

vps()  { ssh $SSH_OPTS "$SSH_DEST" "$@"; }

REPO_ROOT=$(cd "$(dirname "$0")" && pwd)
cd "$REPO_ROOT"
STAGE_REMOTE="/tmp/${APP_NAME}-deploy"
DIST_REMOTE="${DEPLOY_DIR}/dist"

# ── 1. Test SSH connection ────────────────────────────────────────────────────
log "Testing SSH connection to ${VPS_USER}@${VPS_HOST}..."
vps "echo connected" > /dev/null 2>&1 || die "SSH connection failed"
ok "SSH connection established"

# ── 2. Build ──────────────────────────────────────────────────────────────────
if $DO_BUILD; then
  command -v cargo > /dev/null 2>&1 || die "cargo not found (the backend builds with Rust)"

  log "Checking formatting..."
  cargo fmt --check || die "Formatting check failed"

  log "Running clippy..."
  cargo clippy --all-targets -- -D warnings 2>&1 | tail -5 || die "Clippy failed"

  log "Building the release binary..."
  cargo build --release --locked 2>&1 | tail -5 || die "Build failed"

  [ -f target/release/teleuploader ] || die "target/release/teleuploader not found after build"
  ok "Build complete (teleuploader: $(wc -c < target/release/teleuploader | numfmt --to=iec))"
else
  log "Skipping build (--no-build)"
  [ -f target/release/teleuploader ] || die "target/release/teleuploader missing — run without --no-build first"

  # --no-build ships whatever is on disk, so refuse to ship a stale binary.
  NEWEST_SRC=$(find src database -type f -newer target/release/teleuploader 2>/dev/null | head -1)
  if [ -n "$NEWEST_SRC" ]; then
    die "target/release/teleuploader is older than $NEWEST_SRC — refusing to ship a stale build. Re-run without --no-build."
  fi
  ok "Binary is newer than every source file"
fi

# The dashboard is built by CI, never here, but assert the sentinel FILE anyway so a
# deploy run locally with a full build still refuses to ship a half-built dashboard. The
# sentinel is a FILE, not the directory: `[ -d public/build ]` is true for an empty
# folder, which is exactly what a failed `vite build` leaves behind.
[ -f public/build/manifest.json ] || die "public/build/manifest.json not found — build the dashboard first (npm run build)"

# ── 3. Stage on the VPS ───────────────────────────────────────────────────────
log "Staging build at ${STAGE_REMOTE}..."
vps "rm -rf '${STAGE_REMOTE}' && mkdir -p '${STAGE_REMOTE}'"

log "Shipping dist to VPS..."
scp $SSH_OPTS target/release/teleuploader "${SSH_DEST}:${STAGE_REMOTE}/teleuploader" > /dev/null || die "scp failed"

# The migration SQL is DATA, not code: the binary reads it from disk at run time, so
# `teleuploader migrate` cannot find it unless the directory is shipped beside the
# binary. Ship it as a directory so the remote install/rollback loops treat it as one
# atomic unit.
scp -r $SSH_OPTS database/sql "${SSH_DEST}:${STAGE_REMOTE}/sql" > /dev/null || die "scp of database/sql failed"

# The dashboard build is shipped as a NAMED SUBDIRECTORY `$STAGE/public`, never flattened
# into `$STAGE` root. The install loop below globs `"$STAGE"/*.js`; dumping Vite's hashed
# chunks (app-<hash>.js) into the stage root would sweep them into $DIST_DIR's top level,
# where the per-file install would place them, and where restore() — which copies files
# that exist in $PREV and never prunes — would leave them behind permanently: the restored
# binary would be correctly OLD while a hashed asset from the NEW release was still sitting
# beside it.
#
# The explicit destination `${STAGE_REMOTE}/public` (rather than letting scp infer the
# name) removes the other root-vs-subdirectory confusion class entirely: the source is the
# literal path `public` and the destination is the literal path `$STAGE/public`.
scp -r $SSH_OPTS public "${SSH_DEST}:${STAGE_REMOTE}/public" > /dev/null || die "scp of public/ failed"

# The root view. `resources/views/app.html` is the template every Inertia page renders
# through, and the framework resolves `resources/` against APP_BASE_PATH — so shipping the
# built assets without it gives a running server that answers 500 on every page with
# "the view `app` doesn't exist". Only the views directory is needed at runtime: the
# JavaScript in resources/js is compiled into public/build by CI and is not read from disk.
scp -r $SSH_OPTS resources/views "${SSH_DEST}:${STAGE_REMOTE}/resources-views" > /dev/null \
  || die "scp of resources/views failed"

ok "Binary + migration SQL + dashboard assets + root view shipped"

# ── 4. Install + restart + verify (runs on the VPS) ───────────────────────────
# Fed through stdin so the whole remote transaction — atomic install, restart,
# health probe, rollback — happens in one session with no quoting traps.
log "Installing under ${DIST_REMOTE} and restarting ${UNIT}..."
# The expected version is computed HERE (in the repo checkout) and passed in, because
# the remote shell has no access to Cargo.toml — it only receives the binary.
EXPECTED_VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
if ! vps bash -s -- "${STAGE_REMOTE}" "${DIST_REMOTE}" "${UNIT}" "${HEALTH_PATH}" "${MIGRATION_APP}" "${EXPECTED_VERSION}" <<'REMOTE'
set -Eeuo pipefail
STAGE="$1"; DIST_DIR="$2"; UNIT="$3"; HEALTH_PATH="$4"; MIGRATION_APP="$5"; EXPECTED_VERSION="${6:-}"

say()  { echo "[deploy] $*"; }
boom() { echo "[deploy] ERROR: $*" >&2; exit 1; }

[ -f "$STAGE/teleuploader" ] || boom "staged binary not found in $STAGE"
# Fail loudly HERE rather than half-way through the install: the migrator cannot find its
# SQL without this folder, and otherwise that is discovered only after the new binary is
# already on disk.
[ -f "$STAGE/sql/0001_baseline.sql" ] || boom "staged sql/0001_baseline.sql not found in $STAGE — migrations would be a no-op"
# Same sentinel-file rule as the local --check: an empty staged public/ would serve a page
# whose assets all 404, so fail HERE rather than after the new bundle is already on disk.
[ -f "$STAGE/public/build/manifest.json" ] || boom "staged public/build/manifest.json not found in $STAGE — the dashboard would ship without its assets"

# The root view is the other half of the dashboard. Without it every page answers 500
# ("the view `app` doesn't exist") while /health still reports healthy, so assert it here
# — before the restart — rather than discovering it from a probe that reports a bare 500.
[ -f "$STAGE/resources-views/app.html" ] || boom "staged resources-views/app.html not found in $STAGE — every page would answer 500 with \"the view \`app\` doesn't exist\""
command -v systemctl > /dev/null 2>&1 || boom "systemctl not found"
command -v curl > /dev/null 2>&1 || boom "curl not found"
# The migration runs under bws-exec because the binary requires DATABASE_URL and the rest, and systemd
# without DATABASE_URL/BOT_TOKENS/STORAGE_CHANNEL_ID/BASE_URL/PORT — and systemd
# injects those at run time, not into this SSH shell.
command -v bws-exec > /dev/null 2>&1 || boom "bws-exec not found — cannot supply the migration's environment"

# Prefer sudo: on this box the deploy user can write /opt/<app> (so a plain
# write test would pick the no-privilege branch) but restarting a unit, reading
# its journal, or seeing another user's process in `ss` needs root. The CI user
# has NOPASSWD sudo; if it ever loses that, fall back to running as-is so the
# error surfaces from systemd itself instead of silently doing nothing.
as_root() {
  if command -v sudo > /dev/null 2>&1 && sudo -n true 2>/dev/null; then
    sudo -n "$@"
  else
    "$@"
  fi
}

PREV="${DIST_DIR}.previous"
# The launcher lives beside dist/, not inside it, so it needs its own backup: restore()
# iterates $PREV (a copy of DIST_DIR) and would otherwise never see it.
APP_ROOT="$(dirname "$DIST_DIR")"
PREV_LAUNCHER="$(dirname "$DIST_DIR")/bin/teleuploader.previous"
if [ -f "$APP_ROOT/bin/teleuploader" ]; then
  as_root rm -f "$PREV_LAUNCHER"
  as_root cp -a "$APP_ROOT/bin/teleuploader" "$PREV_LAUNCHER"
  say "backed up the launcher to $PREV_LAUNCHER"
fi
if [ -d "$DIST_DIR" ]; then
  as_root rm -rf "$PREV"
  as_root cp -a "$DIST_DIR" "$PREV"
  say "backed up current dist to $PREV"
fi

RESTORE=0
# Set the moment migrations are ATTEMPTED — before the call, not after it. A migration
# that fails halfway has still changed the schema, so "it did not succeed" is not a
# reason to believe the old binary can still run.
MIGRATED=0
restore() {
  [ -d "$PREV" ] || return 0
  say "restoring previous dist"
  local f base
  for f in "$PREV"/*; do
    [ -e "$f" ] || continue
    base="$(basename "$f")"
    if [ -d "$f" ]; then
      as_root rm -rf "$DIST_DIR/$base"
      as_root cp -a "$f" "$DIST_DIR/$base"
    else
      as_root cp -a "$f" "$DIST_DIR/$base.new" && as_root mv -f "$DIST_DIR/$base.new" "$DIST_DIR/$base"
    fi
  done
  # The migrations folder must roll back with the binary, and the revert must be
  # UNCONDITIONAL. Guarding it on `[ -d "$PREV/sql" ]` was wrong on the very first
  # deploy that ships sql/: release N-1 has no such folder, so the branch was
  # skipped and nothing removed $DIST_DIR/sql — the OLD binary was restored while
  # keeping the NEW migrations folder. That is the exact schema/binary skew this
  # deploy is supposed to prevent, introduced by the rollback itself.
  #
  # Both branches now run: restore the previous folder when there was one, otherwise
  # REMOVE the new one. The removal is the case that matters — it is what makes the
  # first P5 deploy leave the previous release exactly as it was.
  if [ -d "$PREV/sql" ]; then
    as_root rm -rf "$DIST_DIR/sql"
    as_root cp -a "$PREV/sql" "$DIST_DIR/sql.restore"
    as_root mv -f "$DIST_DIR/sql.restore" "$DIST_DIR/sql"
    say "restored previous sql/ migrations"
  else
    # The previous release shipped no migrations folder. Leaving the new one behind would
    # pair an old binary with migrations it never shipped.
    as_root rm -rf "$DIST_DIR/sql"
    say "removed sql/ (previous release shipped no migrations folder)"
  fi

  # The dashboard assets must roll back with the binary, and the revert must be
  # UNCONDITIONAL — the identical trap that already bit sql/ above: release N-1 may have
  # shipped no public/, so guarding on `[ -d "$PREV/public" ]` would skip the branch and
  # leave the NEW dashboard serving next to the OLD binary.
  #
  # BOTH branches run. Restore the previous folder when there was one; otherwise REMOVE
  # the new one.
  if [ -d "$PREV/public" ]; then
    as_root rm -rf "$APP_ROOT/public"
    as_root cp -a "$PREV/public" "$APP_ROOT/public.restore"
    as_root mv -f "$APP_ROOT/public.restore" "$APP_ROOT/public"
    say "restored previous public/ dashboard assets"
  else
    as_root rm -rf "$APP_ROOT/public"
    say "removed public/ (previous release shipped no dashboard)"
  fi

  # The root view rolls back with the binary for the same reason, and the same trap
  # applies: release N-1 may have shipped no resources/, so guarding on its presence would
  # leave the NEW view rendering the OLD binary's pages.
  if [ -d "$PREV/resources-views" ]; then
    as_root rm -rf "$APP_ROOT/resources/views"
    as_root cp -a "$PREV/resources-views" "$APP_ROOT/resources/views.restore"
    as_root mv -f "$APP_ROOT/resources/views.restore" "$APP_ROOT/resources/views"
    say "restored previous resources/views"
  else
    as_root rm -rf "$APP_ROOT/resources/views"
    say "removed resources/views (previous release shipped no root view)"
  fi
  # The launcher lives OUTSIDE $DIST_DIR ($APP_ROOT/bin/teleuploader), so the generic loop
  # above never sees it — that loop iterates $PREV, which is a copy of $DIST_DIR. Without
  # this branch a rollback would restore the old binary but leave the NEW launcher in
  # place, and the unit would exec a launcher written for a release that was just undone.
  if [ -f "$PREV_LAUNCHER" ]; then
    as_root cp -a "$PREV_LAUNCHER" "$APP_ROOT/bin/teleuploader.restore" \
      && as_root mv -f "$APP_ROOT/bin/teleuploader.restore" "$APP_ROOT/bin/teleuploader"
    say "restored previous bin/teleuploader launcher"
  else
    # No previous launcher: this was the first deploy to write one. Removing the new one
    # would leave the unit with no ExecStart target at all, so it is kept — and that is
    # safe, because a launcher only ever execs the binary restore() just put back.
    say "no previous launcher to restore (first launcher deploy)"
  fi

  as_root systemctl restart "$UNIT" || true
}

report() {
  echo "=== systemctl status $UNIT ==="
  as_root systemctl status "$UNIT" --no-pager 2>&1 | head -20 || true
  echo "=== journalctl -u $UNIT (last 60) ==="
  as_root journalctl -u "$UNIT" -n 60 --no-pager 2>&1 | tail -60 || true
}

on_error() {
  local rc="$1" line="$2"
  echo "[deploy] ERROR: step failed at line $line (exit $rc)" >&2
  if [ "$RESTORE" = "1" ]; then
    if [ "$MIGRATED" = "1" ]; then
      # Past the point of no return. Rolling the binary back here would revert it
      # onto a schema it cannot read, so we deliberately leave the NEW bundle and
      # the possibly-migrated database in place and hand the decision to a human.
      # See the "POINT OF NO RETURN" block above for the reproduction.
      echo "" >&2
      echo "[deploy] ============================================================" >&2
      echo "[deploy] HARD STOP: migrations were attempted and the deploy then" >&2
      echo "[deploy] failed at line $line. The schema may already be migrated." >&2
      echo "[deploy]" >&2
      echo "[deploy] NOT rolling the binary back: these migrations are not" >&2
      echo "[deploy] reversible, so the previous binary cannot read the current" >&2
      echo "[deploy] schema (e.g. buckets.organization_id is NOT NULL with no" >&2
      echo "[deploy] default). The new bundle is left installed." >&2
      echo "[deploy]" >&2
      echo "[deploy] Decide explicitly, from the logs below:" >&2
      echo "[deploy]   1. If the new binary is healthy enough to serve, fix forward." >&2
      echo "[deploy]   2. If not, re-run this deploy once the fault is understood." >&2
      echo "[deploy]   3. To go back, you need a verified pre-migration dump —" >&2
      echo "[deploy]      this script does not take one, deliberately." >&2
      echo "[deploy] ============================================================" >&2
      echo "" >&2
    else
      restore
    fi
  fi
  report
  exit "$rc"
}
trap 'on_error $? $LINENO' ERR

# Per-file rename on the same filesystem: the running process keeps its old
# inode until the restart, so nothing half-written is ever executed.
#
# The binary AND the sql/ folder are installed. The migrations folder used to be
# dropped here: the loop globbed only *.js, so a staged sql/ was skipped on
# install AND not reverted by restore(), leaving the new binary paired with the
# previous release's migrations — a silent schema/binary skew. Both loops below handle
# it.
RESTORE=1
as_root cp -a "$STAGE/teleuploader" "$DIST_DIR/teleuploader.new"
as_root chmod +x "$DIST_DIR/teleuploader.new"
as_root mv -f "$DIST_DIR/teleuploader.new" "$DIST_DIR/teleuploader"
say "installed teleuploader"

# THE UNIT DOES NOT EXEC THE BINARY DIRECTLY.
#
# ExecStart is:
#     /usr/local/bin/bws-exec teleuploader /opt/teleuploader/bin/teleuploader
# and that last path is a SHELL SCRIPT. On the first Rust deploy it still held the Node
# launcher (`exec /usr/bin/node .../dist/index.js`), so the new binary was installed to
# dist/ and never started: the unit restarted, ran Node, and served the OLD release while
# this script reported success. The binary being present and the unit being active said
# nothing about which implementation was running.
#
# So the launcher is part of the release now, written to the path the unit already names.
# That means the unit file does not have to change — the switch from Node to Rust lives
# entirely inside the artefact this deploy owns.
#
# APP_BASE_PATH is set HERE rather than exported by this script: bws-exec builds the child
# environment from the secret store and never sees a variable this shell exported, so an
# export is not how a variable reaches the process.
# The launcher lives at $APP_ROOT/bin/teleuploader, where APP_ROOT is DIST_DIR's parent —
# the unit execs /opt/teleuploader/bin/teleuploader and DIST_DIR is /opt/teleuploader/dist.
# Putting it inside DIST_DIR would place it at dist/bin/teleuploader, which the unit never
# execs, and the service would keep running whatever was there before.
as_root mkdir -p "$APP_ROOT/bin"
cat > "/tmp/teleuploader-launcher" <<LAUNCHER
#!/bin/sh
# TeleUploader launcher — written by deploy.sh on every release. Do not edit by hand:
# the next deploy overwrites it.
#
# The systemd unit execs this path, so this file decides which implementation runs.
#
# It sets APP_BASE_PATH because the process environment is assembled by bws-exec from the
# secret store, and a variable exported in the deploy shell never reaches it. The framework
# resolves public/, resources/ and storage/ against that root, so it must point at the
# directory that holds dist/ — not at dist/ itself, which holds no public/.
set -eu
export APP_BASE_PATH="\${APP_BASE_PATH:-$APP_ROOT}"
exec "$DIST_DIR/teleuploader" "\$@"
LAUNCHER
as_root cp "/tmp/teleuploader-launcher" "$APP_ROOT/bin/teleuploader.new"
as_root chmod +x "$APP_ROOT/bin/teleuploader.new"
as_root mv -f "$APP_ROOT/bin/teleuploader.new" "$APP_ROOT/bin/teleuploader"
rm -f "/tmp/teleuploader-launcher"
say "installed bin/teleuploader launcher (execs the Rust binary, sets APP_BASE_PATH)"

# The migration SQL is swapped in as a whole directory for the same reason: a half-copied
# set would make the migrator apply a truncated journal.
if [ -d "$STAGE/sql" ]; then
  as_root rm -rf "$DIST_DIR/sql.old"
  if [ -d "$DIST_DIR/sql" ]; then
    as_root mv -f "$DIST_DIR/sql" "$DIST_DIR/sql.old"
  fi
  as_root cp -a "$STAGE/sql" "$DIST_DIR/sql.new"
  as_root mv -f "$DIST_DIR/sql.new" "$DIST_DIR/sql"
  as_root rm -rf "$DIST_DIR/sql.old"
  say "installed sql/ migrations"
fi

# The dashboard assets are swapped in as a whole directory, for the same reason sql/ is:
# a half-copied asset tree would serve a mixture of two releases' hashed chunks. `mv` on a
# directory is atomic within a filesystem. Installed BEFORE the migration and BEFORE the
# restart, so the unit never restarts into a state where it would serve a half-installed
# dashboard.
#
# The destination is `$APP_ROOT/public`, not `$DIST_DIR/public`: the framework resolves
# `public/` against APP_BASE_PATH, which the launcher sets to $APP_ROOT.
if [ -d "$STAGE/public" ]; then
  as_root rm -rf "$APP_ROOT/public.old"
  if [ -d "$APP_ROOT/public" ]; then
    as_root mv -f "$APP_ROOT/public" "$APP_ROOT/public.old"
  fi
  as_root cp -a "$STAGE/public" "$APP_ROOT/public.new"
  as_root mv -f "$APP_ROOT/public.new" "$APP_ROOT/public"
  as_root rm -rf "$APP_ROOT/public.old"
  say "installed public/ dashboard assets"
  PUBLIC_INSTALLED=1
else
  # No dashboard in this release. The launcher still sets APP_BASE_PATH, and a missing
  # public/ simply means the framework serves no static file — the documented
  # backend-only deployment.
  PUBLIC_INSTALLED=0
  say "no public/ in this release — backend-only"
fi

# The root view, installed the same way. `app.html` is the template every Inertia page
# renders through, so a release without it answers 500 on every page while /health still
# reports healthy — the failure that reached production once, because the assets shipped
# and the view did not.
#
# It goes to `$APP_ROOT/resources/views`, which is exactly where the framework looks:
# `resources/` is resolved against APP_BASE_PATH, and the view is named `app`, so the file
# must be `resources/views/app.html`.
if [ -d "$STAGE/resources-views" ]; then
  as_root mkdir -p "$APP_ROOT/resources"
  as_root rm -rf "$APP_ROOT/resources/views.old"
  if [ -d "$APP_ROOT/resources/views" ]; then
    as_root mv -f "$APP_ROOT/resources/views" "$APP_ROOT/resources/views.old"
  fi
  as_root cp -a "$STAGE/resources-views" "$APP_ROOT/resources/views.new"
  as_root mv -f "$APP_ROOT/resources/views.new" "$APP_ROOT/resources/views"
  as_root rm -rf "$APP_ROOT/resources/views.old"
  say "installed resources/views root view"
else
  say "no resources/views in this release"
fi

# ── Apply migrations (P5) ───────────────────────────────────────────────────
# ORDERING IS LOAD-BEARING. Migrations must run:
#   AFTER  the new binary + its sql/ folder are installed — the migrator
#          resolves the SQL relative to the binary, so the folder must
#          already be in place or it exits 1.
#   BEFORE systemctl restart — the P3b binary selects on columns introduced by
#          0001-0003 (buckets.organization_id, organizations, members,
#          s3_credentials). A restart without them crash-loops the unit.
#
# THIS IS THE POINT OF NO RETURN (P5 fix for the schema/binary skew).
#
# Until this line, a failure rolls the whole bundle back to the previous release and
# the database was never touched — that is a genuinely safe rollback, because the old
# binary provably matches the old schema.
#
# From here on the database may have changed, and these migrations are NOT
# reversible. 0002 alone ends with:
#     ALTER TABLE buckets ALTER COLUMN organization_id SET NOT NULL;
#     ALTER TABLE buckets DROP CONSTRAINT buckets_name_key;
# A pre-P3a binary inserts `INSERT INTO buckets (id, name) VALUES (...)`, which now
# fails with "null value in column organization_id violates not-null constraint"
# (reproduced against a real database), and the dropped global unique index is a
# multi-tenancy invariant that restoring the old schema would silently undo.
#
# So restoring the previous binary here is not a recovery — it produces a service
# that cannot serve a single request, while looking like a successful rollback. We
# deliberately do NOT do it: the deploy HARD STOPS and leaves the new binary in place
# for a human to decide. That is the honest failure mode, because the alternative
# silently converts a loud deploy failure into a silent data-model regression.
#
# A `pg_dump` before migrating was considered and rejected: today's migrations happen
# to be non-destructive, but that is a property of the files as written, not a
# guarantee for the next person to add a DROP COLUMN. Restoring a dump would then
# discard real user data during a routine deploy failure, which is strictly worse
# than the loud stop this script now takes.
#
# The migrator is the binary itself, never a separate tool: it needs the same
# environment the unit has, and a standalone migration tool would need its own. A
# transaction-pooled connection would drop the session-scoped advisory lock that keeps
# two concurrent deploys from racing (the
# session-scoped advisory lock mid-migration — see migrate.ts:105-108).
#
# The env is NOT in this shell: systemd injects it at run time via bws-exec
# (ExecStart=/usr/local/bin/bws-exec teleuploader ...), so a bare `node
# teleuploader migrate` over SSH dies before it reaches the database.
# Wrapping the invocation in the same bws-exec the unit uses is what makes the
# secret available, and it keeps the deploy path and the runtime path identical.
say "applying database migrations"
MIGRATED=1
as_root bws-exec "$MIGRATION_APP" -- "$DIST_DIR/teleuploader" migrate --sql-dir "$DIST_DIR/sql"

# Prove the unit execs the launcher this deploy just wrote. Without this, a unit that
# points somewhere else (the old bin/ wrapper running Node, or a binary path that moved)
# starts successfully, serves the PREVIOUS release, and the health probes below only
# discover it if the versions happen to differ. Naming the expectation here turns that
# into one clear error at the right step.
exec_start="$(as_root systemctl show -p ExecStart --value "$UNIT")"
case "$exec_start" in
  *"$APP_ROOT/bin/teleuploader"*) say "unit execs $APP_ROOT/bin/teleuploader" ;;
  *) boom "the unit's ExecStart does not name $APP_ROOT/bin/teleuploader, so this deploy's binary would never run. ExecStart is: $exec_start" ;;
esac

say "restarting $UNIT"
as_root systemctl restart "$UNIT"

active=0
for _ in $(seq 1 30); do
  if as_root systemctl is-active --quiet "$UNIT"; then active=1; break; fi
  sleep 1
done
[ "$active" = "1" ] || boom "$UNIT never became active"

# The port is injected at run time, so it is read off the running PID rather than
# hardcoded — it has already moved once (4189 -> 4000, then 8000 while PORT was ignored).
#
# WAIT FOR THE SOCKET. `systemctl is-active` turns true as soon as the process starts, which
# is before it has finished connecting to PostgreSQL and bound its listener. Probing once,
# immediately after the restart, read an empty socket list and failed a deploy whose service
# came up a second later. The loop below gives it up to 30 seconds and then reports what it
# actually saw.
port=""
for _ in $(seq 1 30); do
  pid="$(as_root systemctl show -p MainPID --value "$UNIT")"
  if [ -n "$pid" ] && [ "$pid" != "0" ]; then
    port="$(as_root ss -ltnpH 2>/dev/null | grep -F "pid=$pid," | head -1 | grep -oE ':[0-9]+' | head -1 | tr -d ':' || true)"
    [ -n "$port" ] && break
  fi
  # A process that died is not going to bind; stop waiting and report it.
  if ! as_root systemctl is-active --quiet "$UNIT"; then
    break
  fi
  sleep 1
done

if [ -n "$port" ]; then
  url="http://127.0.0.1:${port}${HEALTH_PATH}"

  # THE PROBE MUST SEND THE CONFIGURED HOST.
  #
  # The framework's TrustHosts middleware answers a bare 400 to any request whose Host is
  # not the application's APP_URL (here, BASE_URL). Probing 127.0.0.1 directly therefore
  # gets 400 from a service that is serving the public name perfectly — which is exactly
  # what happened: the deploy failed on a 400 while the service was healthy.
  #
  # The Host header is taken from the unit's own BASE_URL, so the probe asks for the same
  # host a real client does, over loopback.
  # `as_root cat` rather than `< /proc/...`: the redirection is performed by THIS shell
  # before `as_root` runs, so it fails with "Permission denied" on a process owned by
  # another user even though root could read it.
  unit_env="$(as_root cat "/proc/${pid}/environ" 2>/dev/null | tr '\0' '\n' || true)"

  probe_host="$(printf '%s\n' "$unit_env" | sed -n 's/^BASE_URL=//p' | head -1 \
    | sed -e 's#^[a-z]*://##' -e 's#/.*##')"
  if [ -z "$probe_host" ]; then
    # APP_URL is the framework's own name and wins when set, so it is the other candidate.
    probe_host="$(printf '%s\n' "$unit_env" | sed -n 's/^APP_URL=//p' | head -1 \
      | sed -e 's#^[a-z]*://##' -e 's#/.*##')"
  fi
  if [ -z "$probe_host" ]; then
    # No configured origin means TrustHosts has nothing to trust, so a 400 here would be
    # the server's correct answer. Say so instead of blaming the service.
    boom "the unit's environment has neither BASE_URL nor APP_URL, so the host is untrusted and every request would be refused. Set BASE_URL to the public origin."
  fi

  say "health-check $url (Host: $probe_host)"
  body="$(curl -fsS -m 5 --retry 15 --retry-delay 2 --retry-connrefused --retry-all-errors \
    -H "Host: ${probe_host}" "$url")"
  say "health: $body"

  # ── version probe — prove the NEW binary is what is running ────────────────
  # /health returning 200 proves A process is alive, not that it is THIS release. This is
  # not hypothetical: the first Rust deploy installed the binary, restarted the unit, and
  # the unit ran the old Node launcher — /health answered {"version":"1.23.0"} while the
  # tree was 2.0.3. Comparing the reported version against the one in Cargo.toml is what
  # makes that a failed deploy instead of a green one.
  reported_version="$(printf '%s' "$body" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p')"
  if [ -n "$EXPECTED_VERSION" ] && [ -n "$reported_version" ]; then
    if [ "$reported_version" = "$EXPECTED_VERSION" ]; then
      say "version: $reported_version (matches the tree being deployed)"
    else
      boom "/health reports version '$reported_version' but this tree is '$EXPECTED_VERSION'. The running process was NOT built from this tree — an old launcher in bin/ or a stale binary in dist/ would both do this. Refusing to call the deploy a success."
    fi
  else
    # Neither value being readable means the probe cannot prove anything, which is the
    # same false green the missing-socket case was. Fail instead of warning.
    boom "could not compare versions (expected='$EXPECTED_VERSION' reported='$reported_version'), so this deploy cannot be verified."
  fi

  # ── site root probe — the dashboard half of the deploy ─────────────────────
  # /health proves the API is alive. It says NOTHING about the dashboard: a unit
  # that migrated, seeded, restarted, served /health perfectly and answered 404 at
  # `/` was reported as a SUCCESSFUL deploy — which is exactly the P4 shipping
  # failure this probe exists to catch.
  #
  # Only run when a dashboard was actually installed. On a backend-only release there is
  # no public/ and 404 at `/` is the correct answer, so demanding 200 there would fail
  # every backend-only deploy.
  if [ "$PUBLIC_INSTALLED" = "1" ]; then
    root_url="http://127.0.0.1:${port}/"
    say "site root probe $root_url"

    # PROVE THE UNIT CAN SEE IT, not just this shell.
    #
    # The launcher sets APP_BASE_PATH with an `export`, so the exec'd binary inherits it and
    # it appears in /proc/<pid>/environ. Reading that is what proves the base path actually
    # reached the process: a curl of `/` cannot tell the difference between a correct path
    # and a missing one when both answer, and this check catches the case where the launcher
    # and the install disagree.
    say "checking the unit's environment carries APP_BASE_PATH"
    # `$unit_env` was read through as_root above; reuse it rather than opening
    # /proc/<pid>/environ again, which a plain redirect cannot do across users.
    if [ -z "$unit_env" ]; then
      say "NOTE: could not read the unit's environment (permissions) — relying on the HTTP probe alone"
    elif printf '%s\n' "$unit_env" | grep -qx "APP_BASE_PATH=${APP_ROOT}"; then
      say "unit environment carries APP_BASE_PATH (matches this release)"
    else
      say "unit environment does NOT carry APP_BASE_PATH=${APP_ROOT}"
      boom "the running unit has no APP_BASE_PATH=${APP_ROOT}, so the framework would not find public/ and the dashboard would 404 at / after a SUCCESSFUL deploy. The launcher in bin/teleuploader is what sets it; check that the unit execs $APP_ROOT/bin/teleuploader and that this deploy wrote the launcher."
    fi

    # -w writes the status and content-type AFTER the body, so both are captured
    # in one request. Status alone is not enough: the S3 catch-all answers 200 for
    # some paths, and what proves the DASHBOARD answered is the HTML content-type.
    root_meta="$(curl -fsS -m 5 --retry 15 --retry-delay 2 --retry-connrefused --retry-all-errors \
      -H "Host: ${probe_host}" \
      -o /tmp/teleuploader-root-probe.body -w '%{http_code} %{content_type}' "$root_url")" \
      || boom "site root probe failed: $root_url did not answer 200 with Host: $probe_host"
    case "$root_meta" in
      200*text/html*) say "site root: $root_meta" ;;
      *) boom "site root probe got '$root_meta', expected 200 with text/html — the dashboard is installed but APP_BASE_PATH is not reaching the unit" ;;
    esac
    rm -f /tmp/teleuploader-root-probe.body
  else
    say "site root probe skipped — no public/ in this release (backend-only)"
  fi
else
  # A missing socket means the process is up but nothing is listening — the service did
  # not actually start serving. This used to be a WARNING, and that is exactly how the
  # first Rust deploy reported success while the OLD Node process was still the one
  # running: the probe found no socket, said so quietly, and the deploy passed. A deploy
  # that cannot prove the service answers is not a successful deploy.
  boom "no listening socket found for pid $pid — $HEALTH_PATH cannot be probed, so this deploy cannot be verified. The unit is active but not serving; check 'journalctl -u $UNIT -n 50'."
fi

# Rollback stays armed across the install, the migration AND the restart, and is
# disarmed only now that the health probe has passed. Leaving it armed past this
# point would mean a later failure (or the exit trap) reverts a deploy that in fact
# succeeded.
RESTORE=0

say "deploy of $UNIT complete (active: $(as_root systemctl is-active "$UNIT"))"
rm -rf "$STAGE"
REMOTE
then
  die "remote deploy failed (see log above)"
fi

# ── Cleanup temp SSH key ──────────────────────────────────────────────────────
if [[ "${VPS_SSH_KEY:-}" == /tmp/* ]]; then
  rm -f "$VPS_SSH_KEY"
fi

echo ""
echo "✓ Deploy complete — ${APP_NAME} is running on ${VPS_HOST} (unit: ${UNIT})"
