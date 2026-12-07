# Plugins

There are two kinds of plugin. Both live in `plugins/`, and each one is a folder with a `plugin.json` file. The whole `plugins/` directory is **compiled into `cairn`** (`include_dir!`, in `cairn-plugins-embedded`; this started because Workers have no filesystem), and `web/scripts/copy-plugins.mjs` copies each `views.js` into the static assets. Adding or changing a plugin therefore means a deploy.

Every schema a manifest names (`schema` for types, `output` for AI capabilities) is also **compiled to Rust at build time** by `cairn-plugins-embedded/build.rs`, so `cairn` never compiles a JSON Schema at runtime. An invalid schema is a build error. The filesystem loader (`FsSource`, used by native tests and tooling) still compiles at load time. See ADR 0013.

```
plugins/
  types/<name>/   plugin.json  schema.json  views.js  [migrations.json]
  ai/<name>/      plugin.json  prompt.md    output.schema.json
```

## Type plugins

`plugin.json`:
```json
{
  "kind": "type",
  "name": "todo",
  "version": 1,
  "title": "To-do",
  "icon": "check-square",
  "schema": "schema.json",
  "index": { "due": "datetime", "done": "bool", "priority": "int" },
  "title_from": "text",
  "edge_kinds": ["subtask-of"],
  "capture": [{ "prefix": "todo:", "field": "text" }, { "prefix": "t:", "field": "text" }],
  "actions": {
    "complete": { "patch": { "done": true }, "discord_button": "Done" },
    "snooze_1d": { "snooze": "+1d", "discord_button": "Tomorrow" }
  },
  "views": "views.js"
}
```

- **The schema is JSON Schema**, the single source of truth. The Rust core validates against it, and the TypeScript types in `web/` are generated from it (`make types`).
- **`index`** lists the payload fields exposed to `where`, `sort` and views. The core copies these into `item.idx.*` on write, so SurrealDB can index them without knowing about payloads. `datetime` fields are normalised to one fixed-width UTC format (`2026-01-01T09:30:00.000Z`, `reltime::canonical`), and so are absolute and relative times in `where` values. Datetimes are stored as strings, so this is what makes comparisons and sorting correct. Missing fields never match `lt`/`lte`/`gt`/`gte`.
- **`capture` matchers** are declarative only: prefix, regex, or JSON-shape match. Plugins never run code during ingest.
- **`actions`** are declarative patches or lifecycle operations. They run identically whether triggered from the UI, from Discord buttons, or as AI-proposed ops.
- **Migrations:** when `version` goes up, add `"migrations": "migrations.json"` to plugin.json and a step to that file, such as `{ "from": 1, "steps": [{ "rename": ["text", "body"] }, { "default": ["priority", 0] }] }`. The available steps are `rename`, `default`, `drop`, `map` (enum remap) and `move` (into a nested object). Migrations are **declarative on purpose**, because the core is Rust and doesn't embed a JS runtime. The core runs them when an outdated item is next edited (in the same op as the edit), or in bulk with `POST /api/v1/admin/migrate-type/{type}[?dry_run=true]` (admin scope). That migrates up to 2000 outdated items per call, in batches of 100, and answers `{ type, version, dry_run, outdated, migrated, failed: [{ id, from, reason }] }`. An item whose migrated payload fails the new schema, or that has a gap in its migration steps, is listed in `failed` and left alone. Bulk batches are ordinary user batches, so they show up in undo. For anything more complicated, write a one-off script against the REST API.

### `views.js` contract (framework-agnostic)

Each renderer is a plain function that receives a DOM element and returns update and destroy hooks. They're served from `/plugins/types/<name>/views.js`. The web app doesn't care what framework, if any, a plugin uses inside it.

```js
/** @type {import('../../../web/src/lib/plugin-api').TypeViews} */
export default {
  card(el, item, ctx)   { /* compact; boards, lists, search results */ return { update(item) {}, destroy() {} } },
  node(el, item, ctx)   { /* canvas node */ },
  detail(el, item, ctx) { /* read-only overview, shown above the payload form */ },
  editor(el, item, ctx) { /* optional: replaces the payload form; see below */ },
  form: { /* optional: tweaks to the base payload form; see below */ },
}
```
**Editing.** Every item's panel has two parts. The **base item part** (tags, pin, links, archive/delete/restore) belongs to the app and is the same for every type. The **payload part** is yours, at whichever of three levels you need:

1. **Nothing.** The app's base form is generated from `schema.json`: a text box for strings (multi-line for `notes`, `context`, `description`), checkboxes, numbers, enum pickers, date-times in the browser's zone with a Clear button, and JSON for nested objects. It's typed rather than all-strings because the server validates against the same schema, so `"true"` or `"3"` would be refused. Most types need nothing more.
2. **`form`: tweak the base form.** Relabel, hide or reorder fields, render a field yourself, and add logic. A custom field is a function `(el, { key, label, required, value, readonly, set }) => { update(value), destroy() }`; call `set(v)` on every change (`undefined` clears it). `validate(payload, item)` returns `{ field: message }` or one message to block the save. `beforeSave(changes, { payload, item })` returns what to send (an edit's changed keys, with `null` meaning clear; a create's full payload).
3. **`editor`: replace the payload form** with your own renderer. Call `ctx.patch({...})` to save, with `null` to clear a field. Use this only when the form model doesn't fit, such as a drawing or a checklist editor. New items are still created with the base form plus your `form` tweaks, because an `editor` needs an existing item.

```js
// plugins/types/reminder/views.js (abridged)
export default {
  card, node, detail,
  form: {
    order: ['message', 'fire_at', 'state'],
    fields: { fire_at: { label: 'When', render: whenField }, channel: { hidden: true } },
    validate: (p) => p.state === 'pending' && new Date(p.fire_at) <= new Date() ? { fire_at: 'Needs a time in the future' } : null,
    beforeSave: (changes, { item }) => (changes.fire_at && item?.payload.state === 'sent' ? { ...changes, state: 'pending' } : changes),
  },
}
```
The types are in `web/src/lib/plugin-api.ts` (`FormHooks`). The server stays the judge: the hooks shape what the UI sends, and every write is still validated against `schema.json`.

Card and node renderers should keep their own controls small (a checkbox, say). A tap anywhere else on a card or row opens the item; taps on `input`, `button`, `a`, `label`, `select` and `textarea` are left to the renderer.

`ctx` gives you `patch(partial)`, `action(name)` (runs one of your `actions` through `POST /api/v1/items/{id}/actions/{name}`), `link(toId, kind)`, `navigate(id)` (opens that item in a window on top), and since 1.1.0 the read-only `query(q)` (items matching a [Query](data-model.md#query)) and `edges()` (every link touching this item), and `theme` (`'light'` or `'dark'`, following the theme the user picked in the web app, which may differ from the OS setting). Style with the CSS custom properties `--fg`, `--muted`, `--line`, `--accent` and `--accent2` rather than fixed colours, so renderers follow the theme. Any renderer you leave out falls back to a generic JSON renderer.

Plugins are trusted code and are **not sandboxed** (single user, your own repo). Revisit this if plugins ever come from anyone else.

## AI capability plugins

An AI capability is a prompt plus an output contract. It doesn't decide when it runs, what it runs on, or which model it uses. Task items decide all of that (see [tasks.md](tasks.md)).

```json
{
  "kind": "ai",
  "name": "triage",
  "version": 1,
  "prompt": "prompt.md",
  "input": { "shape": "items", "fields": ["title", "payload", "tags", "source"] },
  "output": "output.schema.json",
  "apply": "ops.triage"
}
```

- **`apply`** names a built-in, deterministic Rust converter in `cairn-app::ai_apply`. It turns validated output into proposed ops. Converters are code-reviewed Rust and are never generated from model output.
- The output must validate against `output.schema.json`, or the run fails and **nothing is applied**.
- Allowed op kinds are whitelisted per converter. For example, `triage` can set `type`, tags and buckets, but it can't trash or purge anything.
