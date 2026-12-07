# Data model

The Rust types are in `crates/cairn-domain`. The SurrealDB tables are in `schema/`.

## Item

| Field | Type | Notes |
|---|---|---|
| `id` | ULID | Also used as the SurrealDB record key: `item:⟨ULID⟩` |
| `type` | string | Plugin type name, e.g. `todo` |
| `type_version` | int | The plugin schema version this payload conforms to |
| `title` | string | Shown on every renderer. Plugins may derive it. |
| `payload` | object | Owned by the plugin and validated against its JSON Schema |
| `tags` | string[] | Normalized to lowercase kebab-case |
| `lifecycle` | `active` \| `archived` \| `trashed` | See [lifecycle-gc.md](lifecycle-gc.md) |
| `pinned` | bool | Exempt from every automatic lifecycle rule |
| `source` | object | `{ kind: rest\|webhook\|discord\|ui\|task, ref?, label? }` |
| `created_at` / `updated_at` | datetime | |
| `archived_at` / `trashed_at` | datetime? | |

## Edge

Edges are stored in a SurrealDB `RELATION` table (`link`), so you can traverse the graph with `->link->item`.

| Field | Type | Notes |
|---|---|---|
| `id` | ULID | |
| `in` / `out` | item record | Direction is from `in` to `out` |
| `kind` | string | See the core kinds below. Plugins may declare more. |
| `props` | object | Free-form, e.g. `{ weight: 0.8 }` or `{ reason: "…" }` |
| `created_at` | datetime | |

Core edge kinds:

| Kind | Meaning |
|---|---|
| `contains` | bucket → member |
| `relates` | generic, undirected in meaning |
| `blocks` | A must be done before B |
| `derived-from` | summary → sources, or a split item → its original |
| `produced-by` | task-run → task, or output → task-run |
| `after` | task → task it depends on (scheduler chaining) |
| `remind-about` | reminder → item |
| `suggested` | an edge an AI task proposed that is still waiting for review |

## View

| Field | Type | Notes |
|---|---|---|
| `id` | ULID | |
| `kind` | `canvas` \| `board` \| `table` \| `calendar` | |
| `name` | string | |
| `query` | Query | The items this view shows (see below) |
| `layout` | map<ItemId, {x, y, w?, h?, collapsed?}> | Used by canvas views (where each card sits) |
| `config` | object | Per-kind settings: columns, sort order, grouping |

Views are saved in the `view` table and edited through the API (write scope to change, read to list), every change as ops, so it's logged and can be undone:

| Route | Does |
|---|---|
| `GET /api/v1/views[?kind=canvas]` | `{ views: [View] }`, oldest first. |
| `POST /api/v1/views` `{ kind, name, query?, config? }` | Create (201). `name` is trimmed, 1–80 characters (422 `invalid_name`). |
| `GET /api/v1/views/{id}` | One view, layout included. |
| `PATCH /api/v1/views/{id}` `{ name?, query?, config? }` | Rename or change what it shows (op `view.update`). `query` and `config` are replaced whole. |
| `DELETE /api/v1/views/{id}` | Delete (op `view.delete`). Undo brings it back with its layout. |
| `PUT /api/v1/views/{id}/layout` `{ entries: { <item id>: {x, y, …} \| null } }` | Place items (one `view.patch` op per entry, one batch, so one undo step). `null` takes an item off the view. At most 1000 entries; positions must be finite. |

The web app uses them like this:
- **Canvas:** each canvas is a `canvas` view. Its `query` picks the cards (the edit form sets one type and "tagged any of"); where each card sits is its `layout`, saved when a card is dropped. Cards with no entry yet are laid out in a grid below the placed ones and aren't saved until moved. The first canvas is created on first visit.
- **Table:** a saved filter is a `table` view whose `query` is the table's filters and sort.
- **Board:** buckets as columns, worked out from `contains` edges each time; it needs no view.

Buckets come in two kinds. A **manual bucket** is an item of type `bucket` with `contains` edges to its members. A **smart bucket** is a `bucket` item whose payload holds a `query`, so its members are computed and it has no `contains` edges.

The built-in **Getting started** checklist is a manual bucket tagged `onboarding` whose members are setup `todo`s, also tagged `onboarding`. `POST /api/v1/onboarding` (write scope) creates it unless an item with that tag exists in any lifecycle; the steps live in `crates/cairn-app/src/onboarding.rs`. The web UI calls it on a brand-new Cairn.

## Op (ops log)

Ops are append-only. A SurrealDB event (`op_append_only` in `schema/0001_init.surql`) throws on any `DELETE`, and on any `UPDATE` other than GC redaction, which clears `before` and `after` and changes nothing else.

```
{ id, at, actor: user|task-run:<id>|gc|ingest:<source>, kind, target, batch, before?, after?, reverts? }
kind ∈ item.create | item.patch | item.lifecycle | edge.create | edge.delete |
       view.create | view.update | view.delete | view.patch | item.purge
```
An `item.patch` merges `payload`, `idx`, `title`, `tags`, `pinned` and `type_version` (set by plugin migrations), then removes the top-level keys in `unset` (if any) from both `payload` and `idx`. `view.patch` is a layout change.

`after` is the op itself. Since 1.1.0, `before` is what the op replaced, read just before the batch is applied: the whole item for `item.patch` and `item.lifecycle`, the edge for `edge.delete`, the view for `view.update` and `view.delete`, and `{ entry }` (or `{}` if there was none) for `view.patch`. Creations need no `before`; purges keep none. Row ids count up from the batch id, so rows sort in the order they were applied.
When GC purges an item it writes an `item.purge` tombstone op. Older ops for that item get their `before` and `after` cleared, so the deleted content doesn't survive in the history.

## Undo and redo

Undo works from the ops log (`crates/cairn-app/src/history.rs`), so it covers every change the user made, from any tab or device, and survives reloads.

- Only batches by `actor = user` are on the stacks. Captures, reminders firing, task runs and GC are never undone from here.
- Undoing a batch applies the inverse of each op, newest first, as a new batch with `reverts: "undo:<batch>"`. Redo undoes that undo batch, with `reverts: "redo:<undo batch>"`. Nothing in the log is rewritten.
- The stacks are worked out from the user's newest 600 rows: an ordinary batch goes on the undo stack and empties the redo stack; an undo batch moves its target to the redo stack; a redo batch moves back.
- Inverses: create → move to trash (only GC deletes); patch → the touched fields as they were in `before`, cleared again if they didn't exist; lifecycle → the old lifecycle; edge create ↔ delete (the same edge id comes back); view create ↔ delete; view update → old name, query, config; layout → the old entry. A purge can't be undone, nor can changes made before 1.1.0 (no `before`).
- An inverse restores a state the core already accepted, so it goes through `Store::apply` without re-running payload validation.

| Route | Does |
|---|---|
| `GET /api/v1/history` (read) | `{ undo: { batch, summary, at } \| null, redo: … }`, e.g. `"summary": "Moved a card"`. |
| `POST /api/v1/undo` `{ batch? }` (write) | Undo the top of the undo stack. With `batch`, only if that's still the top (409 `history_moved` otherwise), so two tabs can't undo the same thing twice. 409 `nothing_to_undo`, or `cannot_undo` when the target has changed since (an edge already gone, say). |
| `POST /api/v1/redo` `{ batch? }` (write) | The same for redo (409 `nothing_to_redo`). |

In the web app: the ↶ ↷ buttons in the header, Ctrl/Cmd+Z, and Shift+Ctrl/Cmd+Z or Ctrl+Y. Text fields keep the browser's own undo. Undo needs schema migration `0003_undo.surql` (`make vps-migrate`).

## Editing (REST, write scope)

The web UI's detail panel, inbox and canvas use these. Every write goes through `Store::apply` (invariant 2) and is validated against the type's schema.

| Route | Does |
|---|---|
| `POST /api/v1/items` `{ type, payload, tags? }` | Create an item from a full payload (201). `task` and `task-run` are refused (`not_creatable`): runs come only from the scheduler, and task definitions need the DAG lint (M5). |
| `PATCH /api/v1/items/{id}` `{ payload?, tags?, pinned? }` | `payload` is a one-level merge patch: keys are merged, and a `null` value **removes** that key from `payload` and `idx` (op field `unset`). Clearing a required field fails validation (422 `invalid_payload`). `tags` replaces the list. |
| `POST /api/v1/items/{id}/lifecycle` `{ to }` | `active`, `archived` or `trashed`. "Delete" in the UI is always a move to trash, with Undo; only GC purges (docs/lifecycle-gc.md). |
| `POST /api/v1/edges` `{ from, to, kind }` / `DELETE /api/v1/edges/{id}` | Link (409 if that exact link exists) / unlink (404 if gone). |
| `POST /api/v1/items/{id}/move` `{ from?, to? }` | Move between buckets: drop the `contains` link from bucket `from`, add one from bucket `to`, in one batch (one undo step). Leave out `from` to add, `to` to take out. 422 `not_a_bucket`. The board uses it. |
| `POST /api/v1/items/{id}/actions/{name}` | Run one of the type's `actions` (docs/plugins.md): a patch, a snooze and/or a lifecycle change. 404 `unknown_action`. Returns the item. |

`GET /api/v1/types` also returns each type's `schema` URL (`/plugins/types/<name>/schema.json`, served next to `views.js`), `title_from` and `creatable`. The web app builds its generic editor from the schema; the server stays the judge of what's valid.

Two concurrent SurrealDB transactions that touch the same keys (two item writes both updating the title `FULLTEXT` index, for example) abort one of them with "This transaction can be retried". `SurrealHttpStore::apply` resends the whole batch, up to 4 attempts in all: nothing was committed, and the ids are fixed, so a resend is safe.

## Query

One small query language is shared by views, smart buckets, task inputs and the API:

```json
{
  "types": ["todo"],
  "tags_all": ["home"], "tags_any": [], "tags_none": ["someday"],
  "lifecycle": ["active"],
  "where": [{ "field": "due", "op": "lt", "value": "+2d" }],
  "text": "dmv",
  "related_to": { "item": "01J…", "kind": "contains", "depth": 1 },
  "updated_since": "-24h",
  "sort": [{ "field": "due", "dir": "asc" }],
  "limit": 200
}
```
`where` and `sort` may only use core fields or fields a plugin lists in `index`. Relative times (`-24h`, `+2d`) are resolved against the scheduler's clock, so dry runs give the same result every time.
