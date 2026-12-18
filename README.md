# TeleUploader

An S3-compatible object store backed by Telegram, with a web dashboard for browsing
buckets, sharing files and issuing access keys.

**Live:** <https://upload.asepharyana.my.id>

One Rust crate at the repository root. The dashboard is Inertia + React, built by Vite from
`resources/js` — the same layout `laravel new --rust` generates.

## Layout

```
src/                     the Rust application
  app.rs                 route groups and middleware wiring
  config/                configuration sections, read from the environment
  http/handlers/         one module per surface: pages, s3, download, auth, health
  http/middleware/       auth, Inertia's shared props, rate limiting, no-store
  models/                database models
  routes/                web (pages), api (OAuth), s3 (the data plane)
  services/              usage queries, Telegram storage, S3
resources/
  js/app.tsx             createInertiaApp — the frontend entry
  js/pages/              one component per page: Home, Login, Dashboard, Bucket, Error
  js/lib/                shared components, types, actions
  css/app.css            Tailwind entry
  views/app.html         the single root view
public/build/            Vite output (generated, not committed)
database/sql/            the baseline schema
```

## Running it locally

You need Rust 1.99 or newer, Node 24, and a PostgreSQL database.

```sh
npm install
npm run build          # writes public/build
cargo run
```

`npm run dev` runs the Rust server and Vite together, with Vite serving the assets and
reloading the page on a change.

The server resolves `public/`, `resources/` and `storage/` against `APP_BASE_PATH`, which
defaults to the process's working directory. Running from the repository root therefore
finds everything without configuration.

### Required environment

| Variable | Meaning |
| --- | --- |
| `BASE_URL` | Public origin, used for OAuth redirects and share links |
| `DATABASE_URL` | PostgreSQL connection string |
| `BOT_TOKENS` | Comma-separated Telegram bot tokens |
| `STORAGE_CHANNEL_ID` | The chat uploads are written to |
| `APP_KEY` | 32-byte key for session encryption (`cargo run -- key:generate`) |
| `S3_ACCESS_KEY` / `S3_SECRET_KEY` | Bootstrap organization's S3 credential |

`APP_NAME` sets the name the shell and the document title render. `GOOGLE_CLIENT_ID` and
`GOOGLE_CLIENT_SECRET` enable sign-in when both are set.

## URL space

S3 path-style addressing owns the root namespace: `/{bucket}` is a bucket and
`/{bucket}/{key…}` is an object. The dashboard therefore lives under a static `/app`
prefix, so a page can never be parsed as an object and an object can never be parsed as a
page.

| Path | What it is |
| --- | --- |
| `/` | The public file explorer |
| `/app/login` | Sign in |
| `/app/{org}/dashboard` | Storage totals, buckets, S3 keys |
| `/app/{org}/b/{bucket}` | One bucket's objects, with upload |
| `/f/{id}` | A public download link |
| `/{bucket}/{key…}` | The S3 surface |
| `/health` | Health report |

## Checks

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
npm run types:check
npm test
npm run build
```

## Deploying

`./deploy.sh` ships a release binary plus `public/` to a systemd host. CI runs it as
`./deploy.sh --no-build` on every push to `main`, after building the binary and the
dashboard.

The deploy is gated on `public/build/manifest.json` — Vite's own entry table. Without it the
root view cannot resolve a single asset, and `[ -d public/build ]` is true for the empty
directory a failed build leaves behind.

`Dockerfile` and `docker-compose.yml` are a documented fallback. Production does not use
them.
