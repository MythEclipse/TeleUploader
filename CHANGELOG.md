# Changelog

Entries from v1.13.0 to v2.0.14 were not written when they happened: the release workflow
stopped invoking semantic-release at that point, so this file froze at v1.12.19 while the
project moved through 35 tags. From here the file is maintained by hand, from the commit
history, and the release sections below are reconstructed from it.

## [Unreleased]

### Added

* **web:** the dashboard's write actions now have routes. `POST /app/{orgSlug}/buckets`,
  `DELETE /app/{orgSlug}/buckets/{bucketName}`, `POST /app/{orgSlug}/buckets/{bucketName}/move`,
  `DELETE /app/{orgSlug}/buckets/{bucketName}/objects/{*key}`, `POST /app/{orgSlug}/credentials`,
  `DELETE /app/{orgSlug}/credentials/{id}` and `POST /logout` are served by
  `src/http/handlers/console.rs`. Every one re-resolves the tenant from the session and
  enforces the role (`can_write` / `can_manage`), so a slug the caller is not a member of is
  a 404 rather than a cross-tenant write. Before this the dashboard's buttons posted to
  routes that did not exist and the service answered 403.
* **web:** a freshly issued S3 key shows its secret once, in
  `resources/js/lib/issued-credential.tsx`. The handler puts the key pair in the session and
  the dashboard reads it with `pull`, which removes it as it reads, so the value reaches
  exactly one render and a reload or back-navigation shows nothing. The block stays until the
  visitor confirms, the secret is masked until revealed, and the primary action copies an
  `S3_ENDPOINT`/`S3_REGION`/`S3_ACCESS_KEY`/`S3_SECRET_KEY` block rather than a bare string.
* **web:** `GET /build/{*path}` serves the Vite output with `cache-control: public,
  max-age=31536000, immutable`, and `manifest.json` with `no-cache`. Measured before this:
  the build was 752 KB across 15 files and every response carried only `etag` and
  `last-modified`, so a returning visitor revalidated all of it. A content hash in the
  filename is what makes the year safe; the manifest is the one file whose URL does not
  change when its contents do.

### Changed

* **ci:** unified the workflows around a single static musl build per architecture and
  prebuilt-binary container images. `ci.yml` now also runs on pushes to `main` and keeps the
  Rust fmt/clippy/test gates plus PostgreSQL migration assertions alongside the frontend
  typecheck, bun tests and Vite build. `release.yml` validates the tag against `package.json`,
  `Cargo.toml` and `Cargo.lock`, builds each musl target once (`x86_64-unknown-linux-musl` and
  `aarch64-unknown-linux-musl`), uploads `teleuploader-linux-<arch>.tar.gz` archives to the
  GitHub Release, and publishes a multi-arch `alpine:3.21` image to GHCR from those exact
  binaries. `deploy.yml` builds the musl amd64 payload once, uploads it as a workflow artifact,
  and hands it to `deploy.sh --no-build` on the VPS. The `Dockerfile` is now a single-stage,
  non-root `alpine:3.21` runtime with `TARGETARCH` binary selection and a `/health` check.

* **api:** the dashboard's usage and search reads are aggregates, not full-table loads.
  `storage_usage` and `list_buckets` each run one grouped `LEFT JOIN` query instead of a
  `files` scan or a `COUNT` per bucket; `bucket_usage` is one query; `organizations_for_user`
  and `organization_members` are one join each instead of a lookup per row; and
  `search_objects` does the case-insensitive match in SQL with a `LIMIT 50` instead of loading
  200 rows per bucket and filtering in Rust. Wildcards in the search term are escaped, so a
  literal `%` no longer matches every object in the tenant.
* **download:** whole-object GETs are streamed part by part. The S3 `GetObject`, `/f/{id}` and
  the dashboard download now use `stream_range` and `Body::from_stream` instead of buffering
  the object, so a large download no longer holds its full size in resident memory. `BotPool`
  is `Clone` and shares its bots, semaphores and file-info cache across clones, which is what
  lets the response body own the pool.
* **download:** a range read into an uncompressed part asks Telegram for just those bytes.
  `download_byte_range` sends a `Range` header, so a video seek reads the few kilobytes it
  wants instead of pulling and decoding the whole 19 MiB chunk; a server that ignores the
  header still answers correctly through the full-body fallback. Gzip parts keep the old
  path, because a decoder needs the stream from its first byte.
* **upload:** request bodies, chunk buffers, compressed payloads and Telegram retry attempts
  share one `bytes::Bytes` allocation instead of copying. `read_body_bytes` returns the
  collected `Bytes`, `FileChunk::Bytes` and `maybe_compress_chunk` carry it through, and a
  retry reuses the same buffer via `Part::stream_with_length`. `read_chunk` fills a chunk
  with `BytesMut` across short reads and freezes it, and a full-part range read returns the
  decoded part without copying.
* **auth:** better-auth session resolution is one query, not two. The bridge from
  `auth_user.id` to the `users.id` UUID was a second round trip on every signed-in page
  render; it is now a `LEFT JOIN` in the same statement.
* **upload:** a PUT's chunks are sent to Telegram with three in flight. They were sent one
  at a time, so a 500 MB object waited on 27 round trips that do not depend on each other;
  order is preserved, and the chunks are `Bytes` slices of the body, so an in-flight part
  costs nothing beyond its gzip buffer.
* **auth:** each dashboard tenant lookup now returns the organization name with its
  membership row. `resolve_tenant` previously called `organizations_for_user` after proving
  membership just to recover the name, adding a full membership-list query on every dashboard
  and bucket page render.
* **web:** responses are compressed. `tower-http`'s `CompressionLayer` is appended to the
  global middleware group, so the HTML, the stylesheet, the bundles and the S3 data plane all
  get it. Measured against production before this: no response carried a `content-encoding`
  even when the client asked. The home page shipped 105,888 bytes of HTML that gzip makes
  35,081, the stylesheet 132,931 → 19,217, and the entry bundle 417,288 → 131,978.
* **web:** the media preview dialog is loaded on first click rather than with the file list.
  It is the largest dependency the landing page pulled in (40 kB raw) and most visits never
  open it, so `Home` went from 70.6 kB to 6.4 kB and the dialog arrives when it is asked for.
* **web:** the theme survives a reload. `resources/views/app.html` gains an inline script
  that resolves the stored preference before first paint; `startTheme()` was exported but
  never called, so a visitor whose theme was `dark` got a light flash and a document that
  disagreed with its own storage. `app.tsx` now starts the store, which is what keeps the
  toggle's icon and the page in agreement.
* **web:** `app.css` imports `@ui-sdk/core/layer.css` before `web.css` instead of declaring
  `@layer ui-sdk` itself, which is the cascade order the library documents. Two dead
  utilities (`bg-grid`, `text-gradient`) and their call sites are gone.
* **web:** `.btn--icon-sm` is 2rem rather than 1.75rem. 28px was below the WCAG 2.2 pointer
  minimum; the glyph is unchanged, only the hit area grew. A duplicate rule that silently
  overrode the first is removed.

### Fixed

* **deps:** `minimatch` is overridden to 11.0.21, clearing GHSA-c859-jr93-m5j4 that nodemon's `^10.2.1` range could not reach; synced Dependabot lanes now match the manifests the repo has (`3b0e150`).
* **s3:** a signed `GET /` reaches ListBuckets again. The explorer page owns `/`, and
  `carries_s3_signature` existed to tell the two apart but nothing called it, so a signed
  `GET /` parsed the explorer's HTML: aws-cli reported the `list_buckets` call as a 500 and
  rclone failed with an XML parse error. `pages::root` now hands a request carrying an
  `Authorization: AWS4-HMAC-SHA256` header or a presigned `X-Amz-Signature` query to the S3
  handler and renders the page for everything else.
* **s3:** the canonical URI is percent-encoded after dot-segment normalization.
  `normalize_uri` decoded the path and never re-encoded it, so a key with a space — signed
  by the client as `/b/a%20b` — canonicalized to `/b/a b` and the request was refused with
  `SignatureDoesNotMatch`. Every unchanged segment is re-encoded with `aws_encode`.
* **s3:** an object key keeps its empty segments and its trailing slash. `parse_s3_path`
  filtered out every empty path segment, so `PUT /bucket/a//b` addressed the key `a/b` and
  overwrote a different object, and a folder marker written as `PUT /bucket/dir/` was stored
  as `dir`, which a `delimiter=/` listing cannot group.
* **s3:** `max-keys` counts entries, and a common prefix is one entry. Counting objects only
  made a page whose keys all folded into prefixes answer `IsTruncated=false` — a bucket of a
  hundred folders listed two of them and called that complete — and returned every prefix in
  one page however small `max-keys` was. `NextMarker` and `NextToken` now come from the fold
  instead of from the last object, so a page truncated entirely into prefixes carries a token
  instead of a wrong one, and a marker that resumes inside a group does not re-report it.
* **s3:** ListParts honours `part-number-marker` and derives `IsTruncated` from the data. The
  marker was ignored and the flag was hardcoded `false`, so a client with more than a
  thousand parts could not page at all; the response also echoes `PartNumberMarker` now.
* **s3:** ListMultipartUploads pages in key order and names both markers. It ordered by
  `initiated_at`, which made `key-marker` meaningless — the second page re-read the first —
  and answered `IsTruncated=false` with no `NextKeyMarker`/`NextUploadIdMarker`, so a
  truncated listing looked complete. Resuming follows S3's rule: `key-marker` alone takes
  keys strictly greater than it, and `key-marker` with `upload-id-marker` compares the pair,
  because several uploads can share one key.
* **s3:** a DELETE request's `<Key>` is decoded. `parse_delete_objects_body` stored the escaped
  text verbatim, so `a&amp;b.txt` addressed a key that does not exist: the delete answered
  success and the object stayed. `support::xml::unescape_xml` is the single-pass inverse of
  `escape_xml`; a chain of `replace` calls would decode its own output and turn a literal
  `&amp;lt;` into `<`.
* **s3:** a PUT's body is checked against the signed `x-amz-content-sha256`.
  `s3_signing::verify_body_hash` existed, was tested, and was never called, so the signature
  proved who sent the headers and nothing proved the bytes were the ones that were signed: a
  corrupted upload was stored and answered 200. `services::s3::verify_body` now runs on
  `PutObject`, `UploadPart` and the buffered XML bodies; a presigned `UNSIGNED-PAYLOAD`
  claims no hash, so there is nothing to compare and nothing to refuse.
* **s3:** a presigned request is refused before the moment it was signed. Only the expiry was
  checked, so a URL minted for tomorrow worked today. The fifteen-minute skew tolerance
  applies in both directions, so a client a few minutes fast is still served.
* **rate-limit:** the entry dropped at capacity is the one closest to expiry. The store's own
  comment said the oldest entry is dropped, but `HashMap::keys().next()` returns whatever the
  hash order happens to put first, so the counter of the client currently being throttled
  could be discarded and its budget handed back.
* **s3:** multipart abort verifies the upload ID is for the requested bucket/key and is still
  active before deleting parts; mismatches return `NoSuchUpload`. Completion rejects non-final
  parts under S3's 5 MiB minimum. `max-keys=0` returns an empty page, and ListObjectsV2 uses
  the standard `ListBucketResult` XML root.
* **listing:** a prefix is matched literally. `_` and `%` in an S3 `prefix` or a folder
  path were passed to `LIKE` as wildcards, so `list-objects` with `prefix=2024_` also
  returned `2024X…`, and the dashboard's move treated `_` as "any character" — copying and
  deleting objects the caller never named. All three sites share `support::sql::escape_like`,
  and the move now skips a row whose key does not start with the source prefix instead of
  slicing it at a fixed offset.
* **rate-limit:** key the client bucket on the peer address when `TRUST_PROXY` is off. It
  returned the constant `127.0.0.1`, so every client shared one counter and a single busy
  visitor could exhaust the limit for everyone. A forwarded header is still only trusted when
  `TRUST_PROXY` is set, so the header cannot be forged to mint fresh identities.
* **telegram:** bound the `file_id → file_path` cache with `max_capacity`. The `moka` cache
  had only a TTL, and each chunk of a large object is a distinct `file_id`, so the workload
  controlled its size without limit.
* **db:** the housekeeping tick sweeps expired `sessions`, `oauth_states` and `auth_session`
  rows. Its own documentation said sessions were swept, but it only swept the in-memory rate
  limit store, so expired sign-ins and abandoned OAuth attempts accumulated.
* **web:** the root view uses minijinja's comment syntax. A `{{-- --}}` comment (Blade's
  syntax, not minijinja's) shipped in `resources/views/app.html` and the engine read `{{` as
  the start of a variable block, so every page answered 500 while `/health` stayed green and
  the deploy's probe passed. `tests/root_view.rs` now parses the real file with the real
  engine — the check that was missing, since `cargo test`, `npm run build` and the health
  probe all passed on a template that could not render.
* **web:** the bucket page rendered nothing. It destructured `objects.objects` and
  `objects.prefixes`, but `list_objects` returns `{ bucket, prefix, folders, files }`, so
  `files.length` threw on `undefined` for every signed-in visitor. The page now uses the
  `ObjectListing` shape the type file already described.
* **web:** a bucket row's download link points at `/f/<publicId>` instead of `/f/<key>`.
  `download::serve` resolves its id against `files.public_id`, so every link built from the
  S3 key answered 404. `list_objects` now sends the id alongside the key.
* **web:** `bg-panel-2` is not a token and never was, so five call sites had no background
  and no hover state. They use `bg-panel-inset` and `bg-panel-hover`, which exist.
* **web:** the header no longer overflows at 390px. Measured: content was 423px inside a
  390px viewport and the sign-in control was clipped. Nav labels collapse to icons below
  `sm`, the actions cluster cannot shrink, and the nav scrolls instead of pushing the page.
* **web:** the file table is usable on a phone. The type icon and the copy-link action are
  hidden below `sm` — at 390px they took the width the filename needed, and the measured
  result was "screensh…" for a name whose full text is the only way to tell it from its
  neighbour. The credentials table scrolls inside its own card instead of scrolling the
  document 7px sideways.
* **web:** the "New bucket" control creates a bucket. It was a link back to the page it was
  already on.
* **web:** the sign-in link points at `/app/login`. It was `/login`, which no route serves.
* **web:** the loading bar uses the brand colour. It was `#7c5cff`, a violet that appears
  nowhere else in the palette.
* **web:** the dropzone is no longer double-bordered or capped at 24rem. ui-sdk's dropzone
  already draws a dashed border, so the app's own `border-dashed` wrapper drew a second one
  inside it; and the library's `max-width: 24rem` left 384px of a 1232px card in use. The
  wrapper carries the tint only and `max-w-none` lifts the cap.
* **web:** the dark-mode comment in `resources/css/app.css` names
  `resources/views/app.html`, the view that actually exists. It cited `index.html`, a file
  the repository does not have.

* **rust:** a complete port of the backend to `laravel-rust` 0.3 — configuration sections,
  route groups, models, services and support modules in the Laravel-for-Rust layout rather
  than the TypeScript project's domain/application/infrastructure layers. Covers the S3
  surface (SigV4, buckets, objects, multipart), Telegram storage with the bot pool, Google
  OAuth, server-side sessions and the stateless download links.
* **rust:** the 75 vitest suites are ported as Rust integration tests.
* **web:** the dashboard is Inertia + React, generated from the `laravel new --rust`
  starter kit instead of hand-written. `resources/js/app.tsx` boots `createInertiaApp`,
  `resources/views/app.html` is the single root view, and `src/http/middleware/handle_inertia_requests.rs`
  shares `auth`, `flash`, `csrfToken` and `appName` with every page. Each route handler
  renders a page component with its own props (`src/http/handlers/pages.rs`), so the server
  decides what a page sees.
* **web:** the public explorer reads its rows as a page prop (`usage::public_files`), which
  is the bucket-less file listing the SPA used to fetch.
* **api:** `POST /api/upload` is restored — the public uploader the TypeScript service
  exposed and the port dropped while keeping the home page's form. It accepts
  `multipart/form-data` (`file`, optional `fileName`) and `application/json`
  (`{file: base64, fileName}`), answers `{public_id, file_name, mime_type, size_bytes,
  file_type, created_at, download_url}`, and needs no session. It lives in the `api` group
  so `PreventRequestForgery` does not demand a CSRF token a visitor has no way to obtain,
  and its body ceiling is read from `MAX_REQUEST_BODY_BYTES` rather than a constant.
* **web:** the public uploader is a page surface (`resources/js/lib/public-uploader.tsx`),
  mounted on `/` above the file list. Drop or choose files, watch per-file progress, then
  copy the absolute `/f/<id>` link the server returns. It refreshes the listing once per
  batch, not once per file.
* **web:** `GET /upload` puts the public uploader on a page of its own, and the header links
  to it from every page. Embedding it only inside the file list meant a visitor handed this
  site's address had no URL to open and no link to click — the feature existed and could not
  be found. Both surfaces render the same component, so there is one implementation.
* **storage:** a public upload always writes its `file_parts` rows, including a single-chunk
  one. The TypeScript `storeStateless` skipped them when `!single`, which is what left 7,298
  bucket-less rows with no parts to serve from.
* **api:** `POST /app/{orgSlug}/b/{bucketName}/upload` is the dashboard's bucket upload. It
  is a CSRF-protected multipart POST that resolves the tenant from the session and stores
  the bytes through `object::write_object`, so a bucket upload has the same chunking and
  `file_parts` shape as an S3 `PutObject`. It replaces the presign call `QuickUpload` made to
  a route that never existed in this port.

### Changed

* **BREAKING:** the pnpm/moon monorepo is gone. The repository is one crate at the root
  (`teleuploader`) with a single root `package.json` for the Inertia pages — no nested `web/`
  package, no workspace tool to run.
* **BREAKING:** the dashboard no longer has a JSON API. `src/http/web_api.rs` and
  `src/http/handlers/spa.rs` are deleted: there is no `/api/v1` dispatcher and no static
  SPA server, because Inertia visits return page objects. The remaining `/api/v1` routes are
  the OAuth flow and session inspection, which a scripted client needs.
* **BREAKING:** the pages live under a static `/app` prefix (`/app/login`,
  `/app/{org}/dashboard`, `/app/{org}/b/{bucket}`). S3 path-style addressing owns the root
  namespace, so a page at `/{orgSlug}/dashboard` was ambiguous with bucket `<orgSlug>` +
  key `dashboard` and the router refused to register it.
* **deploy:** the artefact is `public/build/` rather than `web/dist/`, and the launcher
  exports `APP_BASE_PATH` (which the framework resolves `public/`, `resources/` and
  `storage/` against) instead of `WEB_DIST_PATH`. The sentinel that gates a deploy is
  `public/build/manifest.json` — Vite's own entry table, without which the root view cannot
  resolve a single asset.
* **web:** `WEB_DIST_PATH` is removed from the configuration, replaced by `APP_NAME`, which
  the shell and the document title render.

### Fixed

* **download:** `/f/<token>` decodes the TypeScript v3 wire layout. The TS service sealed
  `version | nonce | tag | sealed`; the port only understood `version | nonce | sealed`, so
  it fed the TS tag to AES-GCM as the first 16 bytes of ciphertext and answered `InvalidTag`
  for every one. Both layouts share the version byte, key and nonce length, so nothing in
  the header separates them: the decoder now tries its own layout, then the TS one. Measured
  before the fix: 2,320 of the 7,316 bucket-less `public_id`s are TS v3 tokens and the port
  decoded **zero** of them. Verified against the live key on the reported link — it decrypts
  to one part, 56,138 bytes, `screenshot-2026-12-12_14-57-26-brave-browser.png`, `image/png`,
  no trailing bytes.
* **download:** a row with no `file_parts` rows is served from its own `telegram_file_id`
  instead of answering 410. The TypeScript `storeStateless` persisted parts only for a
  multi-chunk upload, so 4,787 bucket-less rows carry a valid document reference and nothing
  in `file_parts`; they answered 410 while Telegram still served the bytes. Archive-entry
  rows are excluded and still answer 410 with a message that names the real reason, because
  their `telegram_file_id` points at the containing ZIP — serving it would hand back a ZIP
  under the entry's name (measured: 2,511 such rows, all with a size that differs from the
  archive's).
* **upload:** an image is stored as a Telegram `document`, never as an `animation`. The
  TypeScript `getFileType` matched `gif` inside a caption its one caller filled with the file
  name, so every GIF became an `animation` and Telegram re-encoded it to MP4 — which then
  served H.264 under `Content-Type: image/gif` with a `.gif` name. The classification now
  comes from the MIME type alone, and only `video/*` and `audio/*` keep a media type.
* **upload:** a bare base64 body has its type read from the magic bytes (PDF, PNG, JPEG, GIF)
  and the detected extension appended to a name that has none, so a base64 PNG is stored as
  `image/png` and downloads as a file the browser opens. Without it the row said
  `application/octet-stream` with no extension. A multipart part uses the framework's
  byte-detected type rather than the browser's claim, which the client controls.
* **tooling:** `scripts/bump-version.mjs` bumps `package-lock.json` too. It was outside the
  sweep, so the lockfile kept the previous version and the first `npm ci` after every release
  rewrote it — a dirty tree from a change nobody made. Measured before the fix: the lockfile
  read `2.0.15` while the package was `2.1.8`, six releases behind. The bump is also no longer
  considered "already applied" when a manifest still disagrees with `package.json`, which is
  what let that drift survive every release.
* **web:** the dashboard's assets are served instead of being swallowed by the S3 catch-all.
  The framework serves `public/` as the router's fallback, which runs only for a request no
  route matched — and `any("/{*path}")` matches every path, so `GET /build/assets/app-…` was
  parsed as bucket `build` and answered with S3 XML `AccessDenied`. Every script and
  stylesheet was refused, so the page rendered blank while `/health` stayed green.
  `/build/{*path}` is registered before the catch-all and re-validates the path it reads.
* **deploy:** `resources/views` ships with the release. Without it every page answered 500
  with "the view `app` doesn't exist" while `/health` reported healthy, because a health
  check never renders a view.
* **s3:** a signed `GET /` is handed to the S3 handler instead of the dashboard page.
  ListBuckets and the site root share that path, and the page route won, so `list_buckets`
  parsed HTML and reported a 500 while every other operation worked.
* **s3:** the S3 surface runs in its own middleware-free route group. `PreventRequestForgery`
  in the `web` group rejected every non-GET request without a CSRF token, so all writes were
  answered with the framework's 403 page while reads worked.
* **s3:** `UploadPart` above 2 MB no longer returns 413. The framework's default body limit
  was rejecting the first multipart part before the handler saw it.
* **s3:** `DeleteBucket` no longer fails with a foreign-key violation. A soft-deleted object
  still held the key while the emptiness check counted live objects only, so a bucket that had
  its objects deleted could never be removed.
* **s3:** the handlers resolve the container's services through `Inject` instead of
  `request.extension()`, which nothing ever populated — the S3 and `/api/v1` surfaces both
  answered "configuration is unavailable" on a healthy server.
* **session:** framework sessions are kept in memory and the app key derives from the
  resolved stateless-link secret, so a deployment without `APP_KEY` or
  `STATELESS_LINK_SECRET` serves requests instead of failing every one of them.
* **deploy:** the release proves what is running. A missing listening socket and a version
  that does not match `Cargo.toml` are hard failures, not warnings — three consecutive deploys
  reported success while production kept serving the previous Node service.

## [1.12.19](https://github.com/MythEclipse/TeleUploader/compare/v1.12.18...v1.12.19) (2026-11-17)


### Bug Fixes

* **deps:** bump esbuild to 0.25.0 for GHSA-67mh-4wv8-2f99 ([8fd48c2](https://github.com/MythEclipse/TeleUploader/commit/8fd48c29b04304efd7ff36ad81ec1d7642190d3b))

## [1.12.18](https://github.com/MythEclipse/TeleUploader/compare/v1.12.17...v1.12.18) (2026-11-12)


### Bug Fixes

* auto-fix code quality ([4ae0fb7](https://github.com/MythEclipse/TeleUploader/commit/4ae0fb7fbab48b02674ca436785f3092056849e6))

## [1.12.17](https://github.com/MythEclipse/TeleUploader/compare/v1.12.16...v1.12.17) (2026-11-06)

## [1.12.16](https://github.com/MythEclipse/TeleUploader/compare/v1.12.15...v1.12.16) (2026-11-06)

## [1.12.15](https://github.com/MythEclipse/TeleUploader/compare/v1.12.14...v1.12.15) (2026-11-05)


### Bug Fixes

* **deps:** stop the auto-merge gate reading its own check run ([448d89c](https://github.com/MythEclipse/TeleUploader/commit/448d89c237b5325f41db56b7196529750b5d8773))

## [1.12.14](https://github.com/MythEclipse/TeleUploader/compare/v1.12.13...v1.12.14) (2026-11-01)

## [1.12.13](https://github.com/MythEclipse/TeleUploader/compare/v1.12.12...v1.12.13) (2026-11-01)

## [1.12.12](https://github.com/MythEclipse/TeleUploader/compare/v1.12.11...v1.12.12) (2026-11-01)

## [1.12.11](https://github.com/asepharyana/TeleUploader/compare/v1.12.10...v1.12.11) (2026-10-30)

## [1.12.10](https://github.com/asepharyana/TeleUploader/compare/v1.12.9...v1.12.10) (2026-10-30)

## [1.12.9](https://github.com/asepharyana/TeleUploader/compare/v1.12.8...v1.12.9) (2026-10-29)

## [1.12.8](https://github.com/asepharyana/TeleUploader/compare/v1.12.7...v1.12.8) (2026-10-28)


### Bug Fixes

* auto-fix code quality ([728c328](https://github.com/asepharyana/TeleUploader/commit/728c328d87478ef3a3a5e1bf6d0c7e97185cc294))

## [1.12.7](https://github.com/asepharyana/TeleUploader/compare/v1.12.6...v1.12.7) (2026-10-28)


### Bug Fixes

* auto-fix code quality ([ca2c93e](https://github.com/asepharyana/TeleUploader/commit/ca2c93eb281c85bbdd602e4950eda00b2d25be3c))

## [1.12.6](https://github.com/asepharyana/TeleUploader/compare/v1.12.5...v1.12.6) (2026-10-28)


### Bug Fixes

* auto-fix code quality ([7011f4c](https://github.com/asepharyana/TeleUploader/commit/7011f4c9eb05006f15377303fe8546deba50cf2f))

## [1.12.5](https://github.com/asepharyana/TeleUploader/compare/v1.12.4...v1.12.5) (2026-10-28)


### Bug Fixes

* auto-fix code quality ([73e7752](https://github.com/asepharyana/TeleUploader/commit/73e7752c3104e7c4a31301898a7c7f319f1af39b))

## [1.12.4](https://github.com/asepharyana/TeleUploader/compare/v1.12.3...v1.12.4) (2026-10-27)

## [1.12.3](https://github.com/asepharyana/TeleUploader/compare/v1.12.2...v1.12.3) (2026-10-27)

## [1.12.2](https://github.com/asepharyana/TeleUploader/compare/v1.12.1...v1.12.2) (2026-10-26)


### Bug Fixes

* auto-fix code quality ([28f63d1](https://github.com/asepharyana/TeleUploader/commit/28f63d14247a519822e7bbd489a09168d48e03f8))

## [1.12.1](https://github.com/asepharyana/TeleUploader/compare/v1.12.0...v1.12.1) (2026-10-26)


### Bug Fixes

* auto-fix code quality ([095bd90](https://github.com/asepharyana/TeleUploader/commit/095bd9031a0f4fba705f9dcfdd1865d6307deee6))

# [1.12.0](https://github.com/asepharyana/TeleUploader/compare/v1.11.0...v1.12.0) (2026-10-25)


### Features

* **api:** add MIME type mapping for Telegram file paths and update Content-Length handling ([2ef30a3](https://github.com/asepharyana/TeleUploader/commit/2ef30a33b876e5d852d918c89589e4661ad237e5))

# [1.11.0](https://github.com/asepharyana/TeleUploader/compare/v1.10.0...v1.11.0) (2026-10-25)


### Features

* **web:** add QuickUpload component for unauthenticated file uploads ([18001cb](https://github.com/asepharyana/TeleUploader/commit/18001cb2867dec4e4d2d287a58f32da0cb53f798))

# [1.10.0](https://github.com/asepharyana/TeleUploader/compare/v1.9.9...v1.10.0) (2026-10-25)


### Features

* **web:** rombak total FE — design token, komponen Radix, tabel file baru ([415af42](https://github.com/asepharyana/TeleUploader/commit/415af420e673ee2911c3b61f7c26b92ef1bc5e4e))

## [1.9.9](https://github.com/asepharyana/TeleUploader/compare/v1.9.8...v1.9.9) (2026-10-24)


### Bug Fixes

* **web:** pewarnaan hitam-putih — base monochrome, danger merah + success hijau saja ([79818c9](https://github.com/asepharyana/TeleUploader/commit/79818c9d9cb3407de0c66b5dbee7372ba3e4c782))

## [1.9.8](https://github.com/asepharyana/TeleUploader/compare/v1.9.7...v1.9.8) (2026-10-24)


### Bug Fixes

* **web:** rapihkan route terautentikasi — Tailwind, hapus legacy CSS, hapus double ThemeProvider ([0ed6272](https://github.com/asepharyana/TeleUploader/commit/0ed6272dbc3f6010f89ef03776130e95bb457b07))

## [1.9.7](https://github.com/asepharyana/TeleUploader/compare/v1.9.6...v1.9.7) (2026-10-24)


### Bug Fixes

* **web:** rapihkan FE — Tailwind-only UI, dialog+theme toggle, bersihkan CSS duplikat ([e75c878](https://github.com/asepharyana/TeleUploader/commit/e75c8787e5ae5c33b36ffca4772f191d4b52023b))

## [1.9.6](https://github.com/asepharyana/TeleUploader/compare/v1.9.5...v1.9.6) (2026-10-24)


### Bug Fixes

* **web:** rapihkan FE — fix lint/format, hapus unused import, spesifikitas CSS ([6eccde8](https://github.com/asepharyana/TeleUploader/commit/6eccde8cb6e922d2df94145f0695630147d3fde7))

## [1.9.5](https://github.com/asepharyana/TeleUploader/compare/v1.9.4...v1.9.5) (2026-10-23)


### Bug Fixes

* **web:** add missing semantic CSS classes file-browser upload public-home ([ad34f24](https://github.com/asepharyana/TeleUploader/commit/ad34f24b3b0563af3101e03be4e5948c77e550be))

## [1.9.4](https://github.com/asepharyana/TeleUploader/compare/v1.9.3...v1.9.4) (2026-10-23)


### Bug Fixes

* **web:** use location.searchStr for redirect; restore semantic CSS for migrated routes ([7bed430](https://github.com/asepharyana/TeleUploader/commit/7bed4309c29204f4e6303eb1a1f1e2d1ad877d9d))

## [1.9.3](https://github.com/asepharyana/TeleUploader/compare/v1.9.2...v1.9.3) (2026-10-23)

## [1.9.2](https://github.com/asepharyana/TeleUploader/compare/v1.9.1...v1.9.2) (2026-10-23)


### Bug Fixes

* **web:** hapus CSS manual pakai Tailwind inline ([0132ae7](https://github.com/asepharyana/TeleUploader/commit/0132ae7799b14759fb0fbdd10df4e76e298e4e56))

## [1.9.1](https://github.com/asepharyana/TeleUploader/compare/v1.9.0...v1.9.1) (2026-10-23)


### Bug Fixes

* **web:** migrate CSS ke Tailwind penuh ([ae5d237](https://github.com/asepharyana/TeleUploader/commit/ae5d237fafc2ea35e4a31a2d3deb4d3cac947c4a))

# [1.9.0](https://github.com/asepharyana/TeleUploader/compare/v1.8.0...v1.9.0) (2026-10-23)


### Features

* **web:** rewrite as shadcn-style SPA (no React hooks, TanStack Stack) ([2ab9da0](https://github.com/asepharyana/TeleUploader/commit/2ab9da02d61ec9fabbb3e16ff5b78d00782c76dc))

# [1.8.0](https://github.com/asepharyana/TeleUploader/compare/v1.7.0...v1.8.0) (2026-10-23)


### Features

* **web:** complete FE rombakan — CSS untuk semua class, hero dashboard, SPA navigation via TanStack Link ([efcf064](https://github.com/asepharyana/TeleUploader/commit/efcf06435981b2b9b6f22925b6e21dc88ddee3bf))

# [1.7.0](https://github.com/asepharyana/TeleUploader/compare/v1.6.2...v1.7.0) (2026-10-23)


### Features

* **web:** improve dashboard bucket navigation and error boundary UX ([330cb08](https://github.com/asepharyana/TeleUploader/commit/330cb080921929ed80ee4f2995bea72bcf160826))

## [1.6.2](https://github.com/asepharyana/TeleUploader/compare/v1.6.1...v1.6.2) (2026-10-23)


### Bug Fixes

* **web:** resolve RPC URL against origin so oRPC link doesn't throw Invalid URL ([069f750](https://github.com/asepharyana/TeleUploader/commit/069f750d403be0d714e5dde84701b10f82307d1d))

## [1.6.1](https://github.com/asepharyana/TeleUploader/compare/v1.6.0...v1.6.1) (2026-10-22)


### Bug Fixes

* **auth:** send nonce to Google so ID token passes verification ([c1358fe](https://github.com/asepharyana/TeleUploader/commit/c1358feba6d0f08b4c7693b19d6ec3262d215bf4))

# [1.6.0](https://github.com/asepharyana/TeleUploader/compare/v1.5.1...v1.6.0) (2026-10-22)


### Features

* restore public file listing on homepage and separate private workspace ([c797cbb](https://github.com/asepharyana/TeleUploader/commit/c797cbbde099a17c52555c7dc9c143c2bd2fdd49))

## [1.5.1](https://github.com/asepharyana/TeleUploader/compare/v1.5.0...v1.5.1) (2026-10-21)


### Bug Fixes

* **orpc:** drop downloadObject, a procedure that could only ever throw ([e65b53c](https://github.com/asepharyana/TeleUploader/commit/e65b53c5795745bf023ae9c2b4b9ae99924a8332))

# [1.5.0](https://github.com/asepharyana/TeleUploader/compare/v1.4.1...v1.5.0) (2026-10-21)


### Features

* **auth:** migrate to the Kana stack — better-auth, oRPC, TanStack ([786bbb1](https://github.com/asepharyana/TeleUploader/commit/786bbb1544b940e877dd1cec551d5f0f7a606080))

## [1.4.1](https://github.com/asepharyana/TeleUploader/compare/v1.4.0...v1.4.1) (2026-10-20)


### Bug Fixes

* **auth:** report googleEnabled on the 401 so the login page stops lying ([e66e1cb](https://github.com/asepharyana/TeleUploader/commit/e66e1cb5c071fdf16ba6edfc055faab347212512))

# [1.4.0](https://github.com/asepharyana/TeleUploader/compare/v1.3.25...v1.4.0) (2026-10-20)


### Features

* **auth:** multi-user file management with Google OAuth sign-in ([d19fb94](https://github.com/asepharyana/TeleUploader/commit/d19fb9475252d35626200c2fe8b26f5a625ebbdd))

## [1.3.25](https://github.com/asepharyana/TeleUploader/compare/v1.3.24...v1.3.25) (2026-10-20)


### Bug Fixes

* auto-fix code quality [skip ci] ([88315ef](https://github.com/asepharyana/TeleUploader/commit/88315ef2a2b07f08d386827b696a38e4375f8e87))

## [1.3.24](https://github.com/asepharyana/TeleUploader/compare/v1.3.23...v1.3.24) (2026-10-20)

## [1.3.23](https://github.com/asepharyana/TeleUploader/compare/v1.3.22...v1.3.23) (2026-10-16)


### Bug Fixes

* auto-fix code quality [skip ci] ([d2d31c1](https://github.com/asepharyana/TeleUploader/commit/d2d31c17b2c1592c3f5fc688c735b3506e9ed660))

## [1.3.22](https://github.com/asepharyana/TeleUploader/compare/v1.3.21...v1.3.22) (2026-10-16)


### Bug Fixes

* auto-fix code quality [skip ci] ([f18f128](https://github.com/asepharyana/TeleUploader/commit/f18f128d169a2d727c5367110179b90be5b5bc6a))
* auto-fix code quality [skip ci] ([9b11f9e](https://github.com/asepharyana/TeleUploader/commit/9b11f9e7b777f69e4d7630529348721065cc44dd))
* auto-fix code quality [skip ci] ([5cd82b9](https://github.com/asepharyana/TeleUploader/commit/5cd82b96fb9fbeb8a7915e37c2aff10022766493))

## [1.3.21](https://github.com/asepharyana/TeleUploader/compare/v1.3.20...v1.3.21) (2026-10-16)


### Bug Fixes

* auto-fix code quality [skip ci] ([d6cf5de](https://github.com/asepharyana/TeleUploader/commit/d6cf5de79fb51744450fc78257168895be9cc995))
* auto-fix code quality [skip ci] ([182dba5](https://github.com/asepharyana/TeleUploader/commit/182dba5bf457b0eb93f4cf82ef8d319783162ed0))
* auto-fix code quality [skip ci] ([0bfdd9d](https://github.com/asepharyana/TeleUploader/commit/0bfdd9d78b92e6a777b09d68b2c605a8809ac09a))

## [1.3.20](https://github.com/asepharyana/TeleUploader/compare/v1.3.19...v1.3.20) (2026-10-16)

## [1.3.19](https://github.com/asepharyana/TeleUploader/compare/v1.3.18...v1.3.19) (2026-10-15)


### Bug Fixes

* auto-fix code quality [skip ci] ([89954ad](https://github.com/asepharyana/TeleUploader/commit/89954ad144b8e86083ce823e370af48a85f735ab))
* auto-fix code quality [skip ci] ([a204ae9](https://github.com/asepharyana/TeleUploader/commit/a204ae9b1f9a68187621b7b5ceacae77bcb7c37f))
* auto-fix code quality [skip ci] ([25bbf21](https://github.com/asepharyana/TeleUploader/commit/25bbf216e1ae4386e67f90120c9d5751cdccc7bf))

## [1.3.18](https://github.com/asepharyana/TeleUploader/compare/v1.3.17...v1.3.18) (2026-10-14)

## [1.3.17](https://github.com/asepharyana/TeleUploader/compare/v1.3.16...v1.3.17) (2026-10-14)

## [1.3.16](https://github.com/asepharyana/TeleUploader/compare/v1.3.15...v1.3.16) (2026-10-14)

## [1.3.15](https://github.com/asepharyana/TeleUploader/compare/v1.3.14...v1.3.15) (2026-10-14)


### Bug Fixes

* **ci:** grant packages: write so the GHCR push is authorized ([da39e48](https://github.com/asepharyana/TeleUploader/commit/da39e48e43c5555f093acc2750ecc5292fca3924))

## [1.3.14](https://github.com/asepharyana/TeleUploader/compare/v1.3.13...v1.3.14) (2026-10-14)


### Bug Fixes

* **ci:** cap the release body, which GitHub limits to 125,000 chars ([341a354](https://github.com/asepharyana/TeleUploader/commit/341a354dfeeedcf247574b688dfa60cf10b2e81e))
* **ci:** make the semantic-release install directory match its PATH entry ([e8983d3](https://github.com/asepharyana/TeleUploader/commit/e8983d322d20b6c13ccc393c291efcd0ca40900a))

## [1.3.13](https://github.com/asepharyana/TeleUploader/compare/v1.3.12...v1.3.13) (2026-10-14)

## [1.3.12](https://github.com/asepharyana/TeleUploader/compare/v1.3.11...v1.3.12) (2026-10-13)


### Bug Fixes

* **ci:** revert the secrets check in the quarantined step condition ([a4942c1](https://github.com/asepharyana/TeleUploader/commit/a4942c117063c587c490e6414f3c2500395ccc38))

## [1.3.11](https://github.com/asepharyana/TeleUploader/compare/v1.3.10...v1.3.11) (2026-10-13)


### Bug Fixes

* **ci:** gate the quarantined suite on its secrets existing ([46500c0](https://github.com/asepharyana/TeleUploader/commit/46500c01d1a110a89dcdecf1b905f2f3ddb6bcca))

## [1.3.10](https://github.com/asepharyana/TeleUploader/compare/v1.3.9...v1.3.10) (2026-10-13)


### Bug Fixes

* **ci:** scope the config placeholders per step, not job-wide ([720f589](https://github.com/asepharyana/TeleUploader/commit/720f5891391a9216c940f1456e29dabd83ee0f3d))

## [1.3.9](https://github.com/asepharyana/TeleUploader/compare/v1.3.8...v1.3.9) (2026-10-13)


### Bug Fixes

* stop a data-only migration from requiring Telegram credentials ([31740f6](https://github.com/asepharyana/TeleUploader/commit/31740f6a1a9d8bf75ed874d29f2bcdc1a21da5fc))

## [1.3.8](https://github.com/asepharyana/TeleUploader/compare/v1.3.7...v1.3.8) (2026-10-13)


### Bug Fixes

* auto-fix code quality [skip ci] ([f4f35a8](https://github.com/asepharyana/TeleUploader/commit/f4f35a84bb908c2e01f245c16df59eecd632812e))
* auto-fix code quality [skip ci] ([dfa2053](https://github.com/asepharyana/TeleUploader/commit/dfa205311147d61a06257b83f01a286ceff2b061))
* auto-fix code quality [skip ci] ([c95e7bf](https://github.com/asepharyana/TeleUploader/commit/c95e7bfe83833560556adf233a01a754cc60a1d8))

## [1.3.7](https://github.com/asepharyana/TeleUploader/compare/v1.3.6...v1.3.7) (2026-10-13)


### Bug Fixes

* auto-fix code quality [skip ci] ([017df3e](https://github.com/asepharyana/TeleUploader/commit/017df3ee5d1fb350712ff3e736bf4a4441d73d7e))

## [1.3.6](https://github.com/asepharyana/TeleUploader/compare/v1.3.5...v1.3.6) (2026-10-13)


### Bug Fixes

* auto-fix code quality [skip ci] ([3230202](https://github.com/asepharyana/TeleUploader/commit/3230202a76298cba78b0f9074bfefd6df0d42ab2))

## [1.3.5](https://github.com/asepharyana/TeleUploader/compare/v1.3.4...v1.3.5) (2026-10-09)


### Bug Fixes

* **deploy:** check the UNIT's env for WEB_DIST_PATH, not just this shell's ([87e4880](https://github.com/asepharyana/TeleUploader/commit/87e4880cb8a90b547896916c54f8dfa665773fea))

## [1.3.4](https://github.com/asepharyana/TeleUploader/compare/v1.3.3...v1.3.4) (2026-10-09)

## [1.3.3](https://github.com/asepharyana/TeleUploader/compare/v1.3.2...v1.3.3) (2026-10-09)


### Bug Fixes

* **s3:** decode XML-escaped etags so multipart uploads complete (item 8) ([77c4800](https://github.com/asepharyana/TeleUploader/commit/77c4800f706fea53e93627542e88eadb6c06d203)), closes [#34](https://github.com/asepharyana/TeleUploader/issues/34) [#39](https://github.com/asepharyana/TeleUploader/issues/39)
* **test:** stop vite from eating BASE_URL, which made the S3 suites untargetable ([9ee5dfd](https://github.com/asepharyana/TeleUploader/commit/9ee5dfd1df88d9099eb35f064b08e74f90464a7b))

## [1.3.2](https://github.com/asepharyana/TeleUploader/compare/v1.3.1...v1.3.2) (2026-10-09)


### Bug Fixes

* **api:** require auth on /api/v1 reads, keeping share links public (item 11) ([6774375](https://github.com/asepharyana/TeleUploader/commit/6774375b609dc1adc8ac9d98bac65e59eabbeb3b))

## [1.3.1](https://github.com/asepharyana/TeleUploader/compare/v1.3.0...v1.3.1) (2026-10-09)


### Bug Fixes

* **test:** stop the offline DSN from reaching a real host, which hung CI ([99ca94e](https://github.com/asepharyana/TeleUploader/commit/99ca94e7160b3f1879bcedbba56b4a0c17c1adbb))

# [1.3.0](https://github.com/asepharyana/TeleUploader/compare/v1.2.9...v1.3.0) (2026-10-09)


### Bug Fixes

* **ci,deploy:** stop the Gitea mirror from deleting main; describe a runtime that exists ([9aec6ab](https://github.com/asepharyana/TeleUploader/commit/9aec6ab26bc3910d8f7901f6853bf63681c8aa99))
* **ci:** declare moon, so the pipeline's own gates can run at all ([0f3bd6f](https://github.com/asepharyana/TeleUploader/commit/0f3bd6fa0abcd3b468fefd65078c8eff76635e9e))
* **ci:** the gate silently skipped every new test file; restore .semrel hooks ([9923c62](https://github.com/asepharyana/TeleUploader/commit/9923c62a963fa8342fcc7e7a2365aa3b7c20be20))
* **db:** correct the false claim that deploy.sh runs migrate.js ([9c5da9a](https://github.com/asepharyana/TeleUploader/commit/9c5da9a690ae6c28c02d39229f19a14e3f4a8fd3)), closes [#0](https://github.com/asepharyana/TeleUploader/issues/0)
* **deploy:** deploy.sh would have shipped a stale bundle after the P1 move ([16709ef](https://github.com/asepharyana/TeleUploader/commit/16709ef7978df758f5ca918296cf8a6aa6949f24))
* **deploy:** P5 — close the schema/binary skew in the migration rollback ([e12b84e](https://github.com/asepharyana/TeleUploader/commit/e12b84ef99a883ca645c2dddcdf8b3284d5d33d1))
* **deploy:** P5 — deploy.sh now actually applies migrations ([cf27d19](https://github.com/asepharyana/TeleUploader/commit/cf27d1907bb73404c660dd8b31da83e0898ef628))
* **deploy:** ship and run the seeder; seed cannot be reached from the VPS ([04faa6f](https://github.com/asepharyana/TeleUploader/commit/04faa6f0827e57d664b65b202d062f1e410c6954))
* **rpc:** oRPC procedures returned contract placeholders, never the controllers ([ec457cf](https://github.com/asepharyana/TeleUploader/commit/ec457cf0294b20a8b7858300573cb6d1004c7b5a))
* **tenancy:** a missing bootstrap membership must not deny every request ([652e239](https://github.com/asepharyana/TeleUploader/commit/652e2392ca339a7b18daafe1fda33ba4d440c20e))
* **test:** one suite, two verdicts for the same missing precondition ([7b426f9](https://github.com/asepharyana/TeleUploader/commit/7b426f9c1792443ae85edce98063a2e5f585a156))
* **test:** the live-database suites passed without asserting anything ([90edac3](https://github.com/asepharyana/TeleUploader/commit/90edac3aae962154754424ae08e0923c0a2169e4))
* **web-api:** close the DELETE catch-all and restore a typecheck that could pass nothing ([3e9e2f6](https://github.com/asepharyana/TeleUploader/commit/3e9e2f6dcfe6e6da07caa95908f349a3d92a68f9))


### Features

* **db:** P2a drizzle schema for all 5 tables plus a real migration baseline ([c9aac9a](https://github.com/asepharyana/TeleUploader/commit/c9aac9a54adb171e753784293b1db29090f073c4))
* **db:** P3a tenancy schema, per-org buckets, and an ordering-safe seed ([397f5a3](https://github.com/asepharyana/TeleUploader/commit/397f5a3008dea53dc2315f97d461734e03a84546))
* **http:** P2b serve the API with Hono instead of the hand-rolled shim ([2bfb6fd](https://github.com/asepharyana/TeleUploader/commit/2bfb6fde3f8b7bed90f888f5eda97dfce6b7e784))
* **P4:** React SPA, /docs from the live router, P5c unfreeze ([a828d58](https://github.com/asepharyana/TeleUploader/commit/a828d5895b0915c1979df9e49aa9a4ed9d3325b6))
* **rpc:** P2c typed oRPC surface for bucket and object management ([688e633](https://github.com/asepharyana/TeleUploader/commit/688e633d015fd91545db634f42cfd58bd1922a04))
* **tenancy:** P3b — scope every bucket read and write to an organization ([57817fa](https://github.com/asepharyana/TeleUploader/commit/57817faeb9b2d38fec63880dc7bd59c237cfadc8))

## [1.2.9](https://github.com/asepharyana/TeleUploader/compare/v1.2.8...v1.2.9) (2026-10-06)


### Bug Fixes

* **build:** keep AbortSignal class name after esbuild renaming ([172cc73](https://github.com/asepharyana/TeleUploader/commit/172cc739ea2f1395488b27c60544a8b96a89f709))

## [1.2.8](https://github.com/asepharyana/TeleUploader/compare/v1.2.7...v1.2.8) (2026-10-06)


### Bug Fixes

* **deploy:** sudo the systemd calls in the remote deploy step ([fefab44](https://github.com/asepharyana/TeleUploader/commit/fefab4494d091a05a756c23e58f88879b6fbef0b))

## [1.2.7](https://github.com/asepharyana/TeleUploader/compare/v1.2.6...v1.2.7) (2026-10-06)

## [1.2.6](https://github.com/asepharyana/TeleUploader/compare/v1.2.5...v1.2.6) (2026-10-06)

## [1.2.5](https://github.com/asepharyana/TeleUploader/compare/v1.2.4...v1.2.5) (2026-10-06)

## [1.2.4](https://github.com/asepharyana/TeleUploader/compare/v1.2.3...v1.2.4) (2026-10-06)

## [1.2.3](https://github.com/asepharyana/TeleUploader/compare/v1.2.2...v1.2.3) (2026-09-18)

## [1.2.2](https://github.com/asepharyana/TeleUploader/compare/v1.2.1...v1.2.2) (2026-09-05)


### Bug Fixes

* **health:** resolve app version in Nix bundle at runtime ([6797dba](https://github.com/asepharyana/TeleUploader/commit/6797dbada27873b14c064e238589e61ad3ecb67c))

## [1.2.1](https://github.com/asepharyana/TeleUploader/compare/v1.2.0...v1.2.1) (2026-09-05)


### Bug Fixes

* **ci:** bump only TeleUploader flake version, not Bun overlay ([f442797](https://github.com/asepharyana/TeleUploader/commit/f442797a86e845853c28dc22432a530560434488))

# [1.2.0](https://github.com/asepharyana/TeleUploader/compare/v1.1.1...v1.2.0) (2026-09-05)


### Features

* **health:** expose app version in /health response ([0782d0f](https://github.com/asepharyana/TeleUploader/commit/0782d0f993a033bb9d84fa1f876e29486751889d))
