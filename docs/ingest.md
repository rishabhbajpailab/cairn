# Ingest

Every adapter ends up in the same place: `auth → pure resolve → spool → consumer → store`. Once auth passes, a capture is never lost (invariant 1). It's durable as soon as it's committed to the SQLite spool on the `cairn` volume, even if SurrealDB is down or the process restarts.

The reply comes back before the item is written:

```json
202 { "capture_id": "01J…", "item_id": "01J…", "type": "todo" }
```

`item_id` is the planned id. The item appears once the consumer runs, usually within seconds, and open browsers refresh through the Hub. If the spool itself can't be written (disk full, volume missing), the reply is `503 spool_unavailable` and the client should retry. That's the only way a capture can fail.

## Auth

API tokens are stored hashed (SHA-256) and each one carries scopes.

Tokens come from two places, checked together:

- **`CAIRN_TOKENS`** in `deploy/cairn.env`, for bootstrap. Run `make hash` to get each hash; changes need the `cairn` container recreated.

  ```
  CAIRN_TOKENS="ui:write:<sha256>;me:admin:<sha256>"
  ```
- **The `api_token` table**, managed from the web UI under **Integrations**. Give each phone, script or app its own token and revoke it there when it's no longer needed. Creates and revokes take effect at once, with no restart.

Cairn generates these tokens itself (`cairn_` + 64 hex characters, from the OS random source), shows each one once, and stores only its SHA-256. `cairn` keeps an in-memory copy of the table, so checking a token never waits on SurrealDB. It loads the table at startup and retries with backoff while SurrealDB is unreachable; until then only `CAIRN_TOKENS` work.

### Token management API

Behind the GitHub sign-in like every non-machine route, and needs a `write` token.

| Route | Does |
|---|---|
| `GET /api/v1/tokens` | `{ tokens: [{ id, name, scopes, source, created_at, revoked, current }], can_admin }`. `source` is `stored` or `config` (`CAIRN_TOKENS`, `id: null`, not revocable here). `current` marks the caller's token. Never returns tokens or hashes. |
| `POST /api/v1/tokens` `{ name, scopes }` | `201 { token, entry }`. `token` appears only in this response. |
| `DELETE /api/v1/tokens/{id}` | `204`. Marks the row revoked (kept for the list) and stops accepting it at once. |

- A token can only grant scopes it holds: a `write` token can create `capture`, `read` and `write` tokens. Only an `admin` token can create or revoke an `admin` token.
- Names are 1–48 characters (letters, digits, spaces, `-`, `_`, `.`) and must be unique, ignoring case, among working tokens, including those in `CAIRN_TOKENS`. The name becomes `source.label` on captures made with the token.
- Only `capture` works from outside the sign-in (`POST /api/v1/capture` is a machine route). `read` and `write` tokens are for signed-in browsers.

| Scope | Can do | Typical use |
|---|---|---|
| `capture` | `POST /api/v1/capture` only | iOS Shortcut, scripts, cron jobs |
| `read` | GET endpoints | dashboards, newsletter pipelines |
| `write` | everything except admin (includes `read` and `capture`), including creating and revoking non-admin tokens | the web UI (behind the GitHub sign-in) |
| `admin` | `POST /api/v1/admin/migrate`, creating and revoking `admin` tokens, GC purge-now | you, from `make` targets |

## REST capture

```http
POST /api/v1/capture
Authorization: Bearer <capture-scoped token>
Content-Type: application/json

{ "text": "todo: renew registration before Dec 15", "tags": ["car"], "type": null, "meta": {} }
```
The endpoint also accepts `text/plain` (the whole body becomes `text`). It returns `202` as described above.

The body can also set `type` and `payload` to make a typed item directly, as long as the payload passes the type's schema. Unknown keys are kept on the raw capture and otherwise ignored.

## iOS Shortcut

One Shortcut covers typing, dictating and sharing from other apps. It needs only a **Capture only** token, which can do nothing but `POST /api/v1/capture`, so it's safe to keep on a phone.

**1. Make the token.** In Cairn, open **Integrations**, create a token named after the phone (say `iPhone`) with scope **Capture only**, and copy it. It's shown once. The name becomes `source.label` on everything the phone captures.

**2. Build the Shortcut.** In the Shortcuts app, tap **+** and name it *Capture to Cairn*. Add these actions in order:

1. **Receive** *Text* and *URLs* input from *Share Sheet* (tap the (i) button and turn on **Show in Share Sheet** if this action isn't offered). Set **If there's no input** to **Ask For** *Text*, so running it from the Action Button or a widget asks you to type or dictate.
2. **Get Contents of URL**
   - URL: `https://<your Cairn host>/api/v1/capture` (exactly that path, no trailing slash)
   - Method: **POST**
   - Headers: `Authorization` = `Bearer cairn_…` (your token, with the word `Bearer` and a space in front)
   - Request Body: **JSON**, with two fields:
     - `text` (Text) = *Shortcut Input*
     - `tags` (Array) with one Text item, `phone`
3. **Get Dictionary Value**: *Value* for `capture_id` in *Contents of URL*.
4. **If** *Dictionary Value* **has any value**:
   - **Get Dictionary Value**: *Value* for `type` in *Contents of URL*, then **Show Notification**: `Saved to Cairn as` *Dictionary Value*.
   - **Otherwise**: **Show Result** *Contents of URL*. Only a capture Cairn accepted has a `capture_id`, so anything else (a `401`, a sign-in page, a `503`) shows on screen instead of failing silently.

The request it sends is exactly this. `cairn-sign-in` lets it through without a GitHub sign-in because `POST /api/v1/capture` is a machine route, and `api::tests::ios_shortcut_request_captures_with_a_capture_only_token` covers it:

```sh
curl -X POST https://<host>/api/v1/capture \
  -H 'Authorization: Bearer cairn_…' \
  -H 'Content-Type: application/json' \
  -d '{"text":"todo: call the dentist","tags":["phone"]}'
# 202 {"capture_id":"01J…","item_id":"01J…","type":"todo"}
```

Run that curl first: if it works, the Shortcut will too.

**3. Put it where your thumb is.**
- *Action Button* (iPhone 15 Pro and later): Settings → Action Button → **Shortcut** → *Capture to Cairn*.
- *Lock Screen*: long-press the Lock Screen → Customize → add the Shortcuts widget.
- *Share Sheet*: share a page, a link or selected text and pick *Capture to Cairn*. A shared link becomes the item's title.
- *Back Tap*: Settings → Accessibility → Touch → Back Tap.

The prefixes work from the phone as they do in the inbox: `todo: …` makes a to-do, `htt: …` parks a thought, `remind: …` a reminder; anything else lands in the inbox tagged `#unsorted` (and `#phone`).

**If it doesn't work**, the *Otherwise* branch shows what Cairn (or the sign-in in front of it) answered:
- `401 unauthorized`: the message says which part failed. *No Authorization header*: the header is missing or its key is misspelled. *Must be `Bearer <token>`*: the value isn't the token (`Bearer` in any case, then the token; a bare `cairn_…` token also works). *Token not recognised*: it was copied incompletely, it's been revoked, or `cairn` couldn't load the token table (look for `api tokens loaded` in `docker compose logs cairn`).
- A GitHub sign-in page instead of JSON: the URL path isn't exactly `/api/v1/capture` or the method isn't POST, so the sign-in didn't let it through.
- `503 spool_unavailable`: Cairn couldn't write the capture to disk. Nothing was saved; run it again.

The token is stored in the Shortcut in plain text. Don't share the Shortcut, and if the phone is lost, revoke the token under **Integrations**: it stops working at once.

## Webhooks

`POST /ingest/webhook/:source` with the header `X-Cairn-Token`. Each source is a `[[webhook]]` entry in `config/cairn.toml`, with the SHA-256 of the token you give the sender (`make hash`):

```toml
[[webhook]]
source = "github"
token_sha256 = "…"
map = { title = "$.issue.title", text = "$.issue.body", tags = ["github", "$.issue.labels[*].name"], type = "todo" }
```

`map` turns the sender's JSON into a capture body, which then goes through the same resolve as a REST capture. Every key is optional:

| Key | Takes | Becomes |
|---|---|---|
| `title` | path or text | the first line of `text`, and so the item's title |
| `text` | path or text | the text, below the title when both are set |
| `tags` | a path or text, or an array of them | tags; a path that selects an array adds every element |
| `type` | path or text | the item type, as `type` in a REST capture |
| `payload` | table of `field = path or value` | the typed payload, as `payload` in a REST capture (fields that select nothing are left out) |

A value that starts with `$` is a JSONPath into the delivery; anything else is used as-is. For `title`, `text` and `type` the first match that is a string, number or boolean wins. The supported JSONPath is a small subset: `$`, `.name`, `['name']` or `["name"]`, `[n]` (negative counts from the end), and `.*` or `[*]`. Filters, slices and `..` are refused when the config is parsed, so `cairn` won't start with a broken map.

The capture keeps the whole delivery under `raw`. **If the map yields neither text nor a payload** (no map, or the delivery doesn't have the fields it names), the delivery's JSON becomes the text and the capture is tagged `unmapped` and with the source name, so nothing is lost and the inbox shows what to fix. If the mapped `type` or `payload` doesn't pass the type's schema, resolve tags it `invalid-payload` and falls back to the inbox, as for REST.

## Discord

**HTTP interactions endpoint:** `POST /integrations/discord/interactions` on `cairn`. It needs no long-running connection.
- Verify `X-Signature-Ed25519` and `X-Signature-Timestamp` against `DISCORD_PUBLIC_KEY`, and reject on failure. Discord sends deliberately invalid requests to test this.
- Respond `{type: 1}` to PING (type 1).
- Slash commands:
  - `/c <text>`: capture
  - `/todo <text> [due]`
  - `/remind <text> <when>`
  - `/find <query>`
  - `/ai status|off` (there is no `on`; re-enabling requires a gateway deploy, see spend-control.md)
- Message context command **"Save to Cairn"** captures the message text and its link.
- Components (buttons) carry a `custom_id` of the form `act:<item_id>:<action>` and run plugin actions.

**Notifier:** the scheduler timer sends reminders through the Discord REST API (`create DM` → `create message`) using `DISCORD_BOT_TOKEN`. Reminder messages include buttons for the type's `actions` that set a `discord_button` label. Quiet hours (`[notify].quiet_hours`) hold a reminder until the window ends.

**Optional, later:** free-text DMs with no slash command need a long-running gateway (WebSocket) client with the message-content intent. On the VPS, `cairn` is a persistent process, so that client could run inside it as another background task. It would post captures through the same `ingest` path. Not built yet.
