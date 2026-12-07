// Renderers for `todo` (ADR 0006): framework-agnostic mount functions returning
// { update(item), destroy() }. ctx: { patch, action, link, navigate, query, edges, theme }.
// No `editor`: the web app's generic, schema-driven form edits to-dos (and can clear `due`).

function el(tag, attrs = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (k === 'class') n.className = v;
    else n.setAttribute(k, v);
  }
  n.append(...children.filter((c) => c !== null && c !== undefined && c !== false));
  return n;
}

const DAY = 86400000;
const PRIORITY = { 0: ['low', ''], 2: ['high', 'warn'], 3: ['urgent', 'bad'] };

function startOfDay(d) {
  const x = new Date(d);
  x.setHours(0, 0, 0, 0);
  return x.getTime();
}

/** "overdue 2 days", "today 17:00", "tomorrow", "Fri 12 Jan"… and how worried to look. */
export function dueLabel(iso, now = new Date()) {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return null;
  const days = Math.round((startOfDay(d) - startOfDay(now)) / DAY);
  const time = d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  if (d < now) {
    const late = Math.max(1, Math.round((now - d) / DAY));
    return { text: days === 0 ? `overdue since ${time}` : `overdue ${late} day${late === 1 ? '' : 's'}`, tone: 'bad' };
  }
  if (days === 0) return { text: `due today ${time}`, tone: 'warn' };
  if (days === 1) return { text: `due tomorrow ${time}`, tone: 'warn' };
  if (days < 7) return { text: `due ${d.toLocaleDateString(undefined, { weekday: 'short' })} ${time}`, tone: '' };
  return { text: `due ${d.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}`, tone: '' };
}

function pills(item, now) {
  const p = item.payload;
  const row = el('span', { class: 'cairn-row' });
  if (p.done) row.append(el('span', { class: 'cairn-pill good' }, 'done'));
  const pr = PRIORITY[p.priority];
  if (pr && !p.done) row.append(el('span', { class: `cairn-pill ${pr[1]}` }, pr[0]));
  if (p.due && !p.done) {
    const d = dueLabel(p.due, now);
    if (d) row.append(el('span', { class: `cairn-pill ${d.tone}`, title: new Date(p.due).toLocaleString() }, d.text));
  }
  if (p.snoozed_until && new Date(p.snoozed_until) > now && !p.done) {
    row.append(el('span', { class: 'cairn-pill', title: new Date(p.snoozed_until).toLocaleString() }, `snoozed till ${new Date(p.snoozed_until).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}`));
  }
  return row.childElementCount ? row : null;
}

function render(root, item, ctx, mode) {
  root.replaceChildren();
  const now = new Date();
  const p = item.payload;
  if (mode !== 'detail') {
    // Only the checkbox toggles; a tap on the text falls through to the host, which opens the item.
    const box = el('input', { type: 'checkbox', 'aria-label': `Done: ${p.text}`, onchange: (e) => ctx.patch({ done: e.target.checked }) });
    box.checked = !!p.done;
    root.append(el('span', { class: 'cairn-todo' }, box, el('span', { class: p.done ? 'cairn-done' : '' }, p.text)));
  }
  const meta = pills(item, now);
  if (meta) root.append(meta);
  if (mode === 'detail') {
    const act = (label, name) => el('button', { type: 'button', onclick: () => ctx.action(name) }, label);
    root.append(
      el(
        'div',
        { class: 'cairn-actions' },
        p.done ? act('Reopen', 'reopen') : act('Mark done', 'complete'),
        !p.done && act('Snooze 1 hour', 'snooze_1h'),
        !p.done && act('Snooze till tomorrow', 'snooze_1d'),
      ),
    );
  } else if (mode === 'card' && p.notes) {
    const first = String(p.notes).split('\n')[0];
    root.append(el('small', { class: 'cairn-meta' }, first.length > 90 ? `${first.slice(0, 90)}…` : first));
  }
}

const mount = (mode) => (root, item, ctx) => {
  render(root, item, ctx, mode);
  return { update: (next) => render(root, next, ctx, mode), destroy: () => root.replaceChildren() };
};

export default {
  card: mount('card'),
  node: mount('node'),
  detail: mount('detail'),
};
