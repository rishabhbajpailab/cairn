# Roadmap

Each milestone should be usable on its own before the next one starts. Tick items off as they land.

## M0: Skeleton (this commit)
- [x] Cloud-native layout: API Worker + gateway Worker, Durable Objects (Scheduler, Hub, Ledger), Queues (CAPTURES, TASKS, DLQs), static assets
- [x] Platform-agnostic libraries, unit-tested natively: domain, store (`MemStore`, `SurrealHttpStore`), plugins, scheduler, GC, app, gateway-core
- [x] Capture → Queue → idempotent consumer, with pure resolution (prefix matchers, inbox fallback)
- [x] Scheduler DO: one alarm set to the next reminder or cron task, Discord reminders with action buttons, quiet hours, hourly backstop
- [x] Gateway: compiled-in caps, Ledger DO reserve/settle, fixed routing, hourly key check, breaker, disable-only switch with `ENABLE_AFTER` deploy re-enable, reconcile endpoint
- [x] Web: inbox, canvas (Svelte Flow), plugin `views.js` loader, live refresh through the Hub

## M1: First deploy (phone → stored item, on the VPS)
- [x] **Move to the VPS** (ADR 0014). `hosts/server` (`cairn`) and `hosts/gateway` (`cairn-gateway`) are native binaries over the same libraries. Captures and task fires go through a durable SQLite spool, the scheduler is a tokio timer, the hub is an in-process broadcast, and the gateway ledger is a SQLite file. Docker Compose has two containers, and the gateway sits on a private network with no published port. Verified natively against SurrealDB 4.0.1, simulating the VPS (EoC data in another namespace, Cairn on a database-level user):
  - migrate (idempotent) → capture → spool → SurrealDB → `item.created` on `/hub`; a bad `?token=` gets 401
  - **SurrealDB outage plus a `cairn` restart:** 3 captures accepted with 202 while the DB was down, still pending after the restart, delivered about 11 s after the DB came back
  - the `cairn` user can't log in to EoC's namespace; each process refuses to start with the other one's secrets
  - Fixed on the way: database-level users need the `surreal-auth-ns` / `surreal-auth-db` headers (this would also have broken Surreal Cloud). The store also treated a plain-text 401 as an empty success, so migrate "succeeded" without running. Both are fixed, with tests.
- [x] **Share EoC's SurrealDB and door** (ADR 0014 amendment): two narrow networks, never EoC's `inside`.
- [x] **GitHub sign-in in front of Cairn** (ADR 0015): Cairn's own OAuth App, through oauth2-proxy v7.15.6 (EoC's version). Machine routes are let through to Cairn's token checks, and a test keeps `deploy/sign-in.cfg` equal to `MACHINE_ROUTES`. Tried against oauth2-proxy built from source, without a real GitHub login.
- [x] **Weekly backups to S3/R2** (ADR 0015): `deploy/backup.sh` from cron. Back up, wipe, re-init and restore were tried end to end (SurrealDB 4.0.1, rclone 1.68.2 against its local backend).
- [x] **SurrealDB on a host of its own** (ADR 0016): shared with EoC on a separate database host, reached over the tailnet at `SURREAL_URL`. `cairn` joins no EoC network, and backups and restores go to that host from throwaway containers. In use since 1 Dec 2026: the namespace made with `deploy/surreal-init.surql` on the real host, migrate, a capture through the sign-in stored there, a restart, and an export over the tailnet. The data then was one migration record, so nothing needed restoring.
- [x] **First real VPS deploy** (28 Nov 2026; on the database host since 1 Dec; `1.0.0-rc.1` from GHCR since 2 Dec): the database host on the tailnet, EoC up with its Cairn changes, `deploy/surreal-init.surql`, the OAuth App, env files and secrets, `make vps-up`, `make vps-migrate`, `sites/cairn.caddy` (docs/deploy.md). CI builds the images on every push and pushes them to GHCR on a version tag (`v0.1.0` is the first); the VPS only pulls.
- [ ] After that deploy: a real GitHub sign-in (done 2 Dec 2026, through the browser), live updates (`/hub`) through the sign-in, one real backup upload to the bucket, and the door starting with and without `sites/cairn.caddy`.
- [x] **Run everything against a live SurrealDB** (4.0.1). `crates/cairn-store/tests/live_surreal.rs` (`make test-live`) runs the whole `Store` contract against a real server: migrations, the `/rpc` envelope, the `surreal-ns` / `surreal-db` headers, `type::record`, `record::id`, `INSERT RELATION`, the unique edge index, `FULLTEXT`, the `op_append_only` event, and purge cascades. Fixes it forced (ADR 0011 amended):
  - **The wire format is now CBOR.** JSON-RPC parsed strings like `"note:abc"` into record ids, and RFC 3339 strings into datetimes, nested values included. That broke `op.target` and would have silently retyped payloads and raw captures.
  - `option<…>` fields reject NULL, so the store omits keys instead of sending null.
  - Datetimes are stored as strings, so `idx` datetimes and `where` values now use one canonical fixed-width UTC format.
  - Ordering filters no longer match missing fields: SurrealQL sorts NONE first, and `MemStore` didn't match them.
  - Namespace and database must exist up front: `make db-init` locally.
- [ ] Browser click-through of the web UI served by `cairn` (inbox, canvas, live refresh).
- [x] **First-run guidance in the web UI.** A welcome page that checks the token and explains how to make one, an inbox and canvas that say what to do when empty, capture hints, and a seeded "Getting started" checklist (`POST /api/v1/onboarding`, `cairn_app::onboarding`): a bucket of setup to-dos (capture token, iOS Shortcut, timezone, Discord, spend limits, backup, canvas). Seeded once on a brand-new Cairn and never again once archived or trashed. Clicked through with Playwright against `cairn` and SurrealDB 4.0.1. Fixed on the way: a `write` token couldn't capture, although docs/ingest.md said it could, so the inbox's capture box never worked with the `ui:write` token.
- [ ] **Check AI Gateway BYOK with OpenRouter.** Cloudflare docs (checked 2026-11-26) confirm the design. The live checks still need a deploy:
  - [x] Stored keys are injected on provider passthrough (`/openrouter/...`) only when no provider `Authorization` header is sent. The gateway sends none, and a test asserts that.
  - [x] `cf-aig-byok-alias` selects a non-default stored key on passthrough requests (the alias is ignored only on Unified Billing endpoints, which Cairn doesn't use).
  - [x] Spend-limit rules and analytics can filter and split by custom metadata (`cf-aig-metadata`). Spend limits are eventually consistent, so they remain the outer net and the ledger stays primary.
  - [x] Added `cf-aig-no-wholesale: true`. Without it, a missing or mistyped stored key could fall back to Unified Billing, charging Cloudflare credits and bypassing the OpenRouter key limit. It now fails with error 2044.
  - [ ] Trailing `/v1`: the OpenRouter page shows both `…/openrouter/chat/completions` and `…/openrouter/v1/chat/completions`. `AIG_BASE_URL` uses `/v1`; confirm with one real call.
  - [ ] Whether `GET …/openrouter/v1/key` is proxied with the stored key (not documented). If not, set `key_check = "best-effort"` (after setting both dashboard limits). Reconcile then reports `ok: null`. A later option is reconciling against AI Gateway analytics (GraphQL `aiGatewayRequestsAdaptiveGroups`, `sum { cost }`) via a read-only Account Analytics token.
  - [ ] Optionally also turn on **Require provider credentials** on the gateway, which enforces the same thing as `cf-aig-no-wholesale` on the dashboard side.
- [x] API tokens in the `api_token` table, created and revoked from the web UI (**Integrations**, `GET/POST /api/v1/tokens`, `DELETE /api/v1/tokens/{id}`). `CAIRN_TOKENS` stays for bootstrap: the first browser needs a token before it can make others.
- [x] Webhook JSONPath mapping (`[[webhook]].map`, `cairn_app::webhook_map`): title, text, tags, type and payload from a small JSONPath subset, checked when the config is parsed. A delivery the map can't read is kept, tagged `unmapped`.
- [x] iOS Shortcut documented and working (docs/ingest.md § iOS Shortcut). Captured from an iPhone against the VPS on 2026-12-07. The first try failed because the header held the bare token without `Bearer `; Cairn now accepts that too.

### Done on the way, for the legacy Workers path
- [x] **Build the Workers for `wasm32-unknown-unknown`** (`make build-workers`). Both build with `worker-build --release` and no code changes. Sizes: API 5.8 MB raw / 1.57 MB gzipped, gateway 1.1 MB / 0.35 MB.
- [x] **Keep the cold path under the CPU limit** (ADR 0013). Free allows 10 ms of CPU per request, and runtime JSON Schema compilation alone took 30–45 ms on a new isolate's first request. Schemas are now compiled to Rust at build time (`cairn-plugins-embedded`), which brings the cold registry load to 3–4.5 ms (`make coldstart`). On the VPS there is no per-request CPU limit, so this is now a startup nicety.
- [x] `wrangler dev` end to end (wrangler 4.168, local SurrealDB 4.0.1): `make migrate` (idempotent), then REST capture → CAPTURES queue → consumer → SurrealDB → `GET /api/v1/items/{id}` and `/api/v1/query`, plus an `item.created` event on a `/hub` WebSocket. A bad `?token=` gets 401, and the static web app and SPA fallback are served. The browser UI itself hasn't been clicked through yet.

## M2: See it (web)
- [x] **Themes and an animated background** (client-side only). Six preset themes plus a custom one, each a base (light, dark or auto) and two accent colours. Text, lines, readable accent text and button text are derived, so any two colours stay legible. The background effects (`web/src/lib/backdrop/effects.ts`: drift, breathing, pulse, fractal) draw only the theme's colours, at low opacity, on a ~160 px canvas stretched to the viewport. They run at 24 fps or less, pause in hidden tabs and hold still under reduced motion. In headless Chromium each one kept the main thread 1–2.5% busy. The choice is saved per browser.
- [x] **Table view with filters (1.1.0).** Type, status, title words, tags (all / any / none) and the type's indexed fields (`is`, `before`/`after` with `+2d`-style times, `<`, `≥`, `is set`…), sortable columns, and filters saved as `table` views.
- [x] **Richer `todo`, `hold-that-thought` and `bucket` renderers (1.1.0).** To-dos show priority, due (overdue in red, today and tomorrow in amber) and snoozes, with Done and Snooze buttons in the window. Parked thoughts show their context, when they come back, and Tomorrow / Next week / Archive. Buckets show their colour, how many items they hold and how many to-dos are done, and list their members. Renderers can now `query` and read `edges` (docs/plugins.md), and `ctx.action` runs plugin actions (`POST /api/v1/items/{id}/actions/{name}`).
- [x] **Editing in the web UI (1.0.0-rc.2).** Tap a row in the inbox or a card on the canvas to open the item in a glass window: translucent and blurred, so the background effect shows through. Following a link opens the next window on top, and the ones behind step back with their title bars visible; tap one to return to it. On phones it's a card stack. The stack is the URL (`#/item/<a>/<b>/…`), so back closes one level. Only the top four layers fan out. Solid panes under `prefers-reduced-transparency`. Its payload form is the app's base form, generated from the type's JSON Schema. A plugin can tweak it with `form` hooks (field UI, hidden fields, `validate`, `beforeSave`; `reminder` uses them) or replace it with an `editor` (docs/plugins.md). The panel also has tags, pin, links (add by searching, remove), and archive, delete (to trash) and restore, each with Undo. The inbox has *Last 7 days / All / Archived / Trash* tabs, title search, select mode for bulk archive, delete or restore, and *+ New* for typed items (a bucket, say). On the canvas, tapping a link offers to remove it, and Delete/Backspace trashes selected cards. API: `POST /api/v1/items`, `DELETE /api/v1/edges/{id}`, and `null` in a `PATCH` payload clears a field (docs/data-model.md § Editing). Clicked through with Playwright (desktop, and an iPhone 13 profile) against `cairn` and SurrealDB 4.0.1. Fixed on the way:
  - concurrent writes could fail with SurrealDB's "Transaction conflict … can be retried" (seen when the checklist seed met a capture on a fresh database); `apply` now resends the batch, with a live test of 24 parallel batches
  - Undo in a toast did nothing; the capture box could wipe text typed while the previous capture was still sending; tapping a to-do's text toggled it instead of opening it
- [x] Item detail view; archive, trash and restore in the UI
- [x] **Bulk plugin migration (1.1.0):** `POST /api/v1/admin/migrate-type/{type}[?dry_run=true]` runs a type's `migrations.json` over outdated items and reports what it couldn't migrate. Editing an outdated item migrates it first.

## M3: Arrange it (canvas)
- [x] **Canvas layout saved per view (1.1.0).** Each canvas is a view with its own name, filter (a type and tags) and card positions, saved on drop and the same in every browser. Several canvases, created, renamed and deleted from the toolbar.
- [x] **Drag to link (1.1.0):** drop a card's line on another card (anywhere on it) and pick the kind; `contains` always points from the bucket. Dropping a card onto a bucket puts it in the bucket.
- [x] **Board view (1.1.0):** buckets as columns plus *Not in a bucket*; drag between columns (or a card's Move menu on a phone) moves it in one undo step (`POST /api/v1/items/{id}/move`). Smart buckets list what their query finds.
- [x] **Undo/redo from the ops log (1.1.0).** Every op logs `before`; `GET /api/v1/history`, `POST /api/v1/undo` and `/redo`; ↶ ↷ in the header and Ctrl/Cmd+Z, Shift+Ctrl/Cmd+Z. Needs schema migration 0003 (docs/data-model.md § Undo and redo).

## M4: Discord
- [ ] Component buttons → plugin actions (`act:<id>:<action>`)
- [ ] `/remind` with natural-language time parsing (deterministic parser first)
- [ ] `/find`
- [ ] Morning digest DM

## M5: Tasks and AI
- [ ] TASKS consumer: run keys, input resolution, fan-out, gateway calls, apply or review
- [ ] DAG lint on save; dry-run endpoint
- [ ] `ai/triage` (on-ingest) and `ai/digest` (nightly), with `ai_apply` converters
- [ ] Review queue for `suggested` items and edges (canvas + Discord)
- [ ] `builtin/reconcile` → gateway `/v1/reconcile`

## M6: Lifecycle
- [ ] `builtin/gc` with policies, dry run and purge cascade
- [ ] `nudge` action in the digest
- [ ] `builtin/export` to R2 (JSON + Markdown)
- [ ] Tiered condensation (working → memory → core): a `tier` field plus `ai/condense` and `ai/distill` tasks with fan-out by bucket

## Later
- More types: `calendar-entry` (with CalDAV sync hooks), `research`, `idea`, `link`
- Delete `workers/*` once the VPS deploy has run for a while (ADR 0014)
- An auth layer in front of the web UI (e.g. the reverse proxy's forward auth), now that Cloudflare Access doesn't sit there
- Optional always-on Discord gateway client for free-text DMs (easy now: a background task in `cairn`)
- Embeddings and semantic search (budget roughly 3–6 KB per item)

## Open questions
- Lazy versus eager plugin migrations once there are a lot of items
- Calendar: does Cairn become the source of truth, or mirror an external calendar?
