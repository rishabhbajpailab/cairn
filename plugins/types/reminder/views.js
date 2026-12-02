// Renderers for `reminder` (ADR 0006). Editing uses the app's base form, tweaked with
// `form` below: no `editor`, because a form generated from schema.json is nearly right.

function render(root, item) {
  root.replaceChildren();
  const title = document.createElement('strong');
  title.textContent = item.payload.message ?? item.title;
  const meta = document.createElement('small');
  meta.className = 'cairn-meta';
  meta.textContent = `${item.payload.state ?? "pending"} · ${new Date(item.payload.fire_at).toLocaleString()}`;
  root.append(title, meta);
}

const mount = (root, item) => {
  render(root, item);
  return { update: (next) => render(root, next), destroy: () => root.replaceChildren() };
};

// ── editing: tweaks to the base form (web/src/lib/plugin-api.ts, FormHooks) ──

const pad = (n) => String(n).padStart(2, '0');
const toLocal = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

/** fire_at: a date-time input plus one-tap presets. */
function whenField(el, field) {
  const input = document.createElement('input');
  input.type = 'datetime-local';
  input.setAttribute('aria-label', field.label);
  input.readOnly = field.readonly;
  const show = (v) => (input.value = v ? toLocal(new Date(v)) : '');
  show(field.value);
  input.addEventListener('input', () => field.set(input.value ? new Date(input.value).toISOString() : undefined));
  const presets = [
    ['In 1 hour', () => new Date(Date.now() + 3600e3)],
    ['Tomorrow 9:00', () => { const d = new Date(); d.setDate(d.getDate() + 1); d.setHours(9, 0, 0, 0); return d; }],
    ['Next week', () => new Date(Date.now() + 7 * 86400e3)],
  ];
  const buttons = presets.map(([label, at]) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = label;
    b.disabled = field.readonly;
    b.addEventListener('click', () => {
      const d = at();
      d.setSeconds(0, 0);
      show(d.toISOString());
      field.set(d.toISOString());
    });
    return b;
  });
  el.replaceChildren(input, ...buttons);
  return { update: show, destroy: () => el.replaceChildren() };
}

const form = {
  order: ['message', 'fire_at', 'state'],
  fields: {
    fire_at: { label: 'When', render: whenField },
    channel: { hidden: true }, // only "discord" exists so far
  },
  validate(payload) {
    if ((payload.state ?? 'pending') === 'pending' && payload.fire_at && new Date(payload.fire_at) <= new Date()) {
      return { fire_at: 'A pending reminder needs a time in the future' };
    }
  },
  beforeSave(changes, { item }) {
    // Moving the time of a reminder that already fired re-arms it.
    if (changes.fire_at && item && item.payload.state === 'sent' && !('state' in changes)) {
      return { ...changes, state: 'pending' };
    }
    return changes;
  },
};

export default { card: mount, node: mount, detail: mount, form };
