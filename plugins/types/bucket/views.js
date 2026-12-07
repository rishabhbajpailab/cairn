// Renderers for `bucket` (ADR 0006). A manual bucket holds what it `contains`; a smart bucket
// shows what its query finds. Cards show how much is in it and how many to-dos are done; the
// detail view lists the members. No `editor`: the web app's schema form edits the bucket.

function el(tag, attrs = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (k === 'class') n.className = v;
    else if (k === 'style') n.style.cssText = v;
    else n.setAttribute(k, v);
  }
  n.append(...children.filter((c) => c !== null && c !== undefined && c !== false));
  return n;
}

const SAFE_COLOR = /^(#[0-9a-f]{3,8}|[a-z]+)$/i;

async function members(item, ctx) {
  const p = item.payload;
  if (p.smart && p.query && typeof p.query === 'object') return ctx.query({ ...p.query, limit: 200 });
  const edges = await ctx.edges();
  const ids = new Set(edges.filter((e) => e.from === item.id && e.kind === 'contains').map((e) => e.to));
  if (!ids.size) return [];
  const related = await ctx.query({ related_to: { item: item.id, kind: 'contains' }, limit: 500 });
  return related.filter((i) => ids.has(i.id));
}

function summary(list) {
  const todos = list.filter((i) => i.type === 'todo');
  const done = todos.filter((t) => t.payload.done === true).length;
  const parts = [`${list.length} item${list.length === 1 ? '' : 's'}`];
  if (todos.length) parts.push(`${done}/${todos.length} to-dos done`);
  return { text: parts.join(' · '), ratio: todos.length ? done / todos.length : null };
}

function render(root, item, ctx, mode, state) {
  const p = item.payload;
  const seq = ++state.seq;
  root.replaceChildren();
  const color = typeof p.color === 'string' && SAFE_COLOR.test(p.color) ? p.color : null;
  if (mode !== 'detail') {
    root.append(
      el(
        'span',
        { class: 'cairn-row' },
        color && el('span', { class: 'cairn-swatch', style: `background:${color}` }),
        el('strong', {}, p.name ?? item.title),
        p.smart && el('span', { class: 'cairn-pill' }, 'smart'),
      ),
    );
  }
  // The detail view sits above the form, which already shows the description.
  if (p.description && mode === 'card') root.append(el('small', { class: 'cairn-meta' }, p.description));
  const line = el('small', { class: 'cairn-meta' }, '…');
  const bar = el('div', { class: 'cairn-progress', hidden: '' }, el('span'));
  root.append(line, bar);
  const list = mode === 'detail' ? el('ul', { class: 'cairn-members', 'aria-label': 'In this bucket' }) : null;
  if (list) root.append(list);

  members(item, ctx)
    .then((ms) => {
      if (seq !== state.seq) return; // a newer render took over
      const s = summary(ms);
      line.textContent = ms.length ? s.text : p.smart ? 'Nothing matches yet' : 'Empty: drop items onto it on the canvas or board';
      if (s.ratio !== null) {
        bar.hidden = false;
        bar.firstChild.style.width = `${Math.round(s.ratio * 100)}%`;
        bar.setAttribute('role', 'progressbar');
        bar.setAttribute('aria-valuenow', String(Math.round(s.ratio * 100)));
        bar.setAttribute('aria-label', 'To-dos done');
      }
      if (list) {
        for (const m of ms.slice(0, 30)) {
          const done = m.type === 'todo' && m.payload.done === true;
          list.append(
            el(
              'li',
              {},
              el('a', { href: `#/item/${m.id}`, class: done ? 'cairn-done' : '', onclick: (e) => (e.preventDefault(), ctx.navigate(m.id)) }, m.title || m.type),
              ' ',
              el('small', { class: 'cairn-meta' }, m.type),
            ),
          );
        }
        if (ms.length > 30) list.append(el('li', { class: 'cairn-meta' }, `and ${ms.length - 30} more`));
      }
    })
    .catch(() => {
      if (seq === state.seq) line.textContent = '';
    });
}

const mount = (mode) => (root, item, ctx) => {
  const state = { seq: 0 };
  render(root, item, ctx, mode, state);
  return {
    update: (next) => render(root, next, ctx, mode, state),
    destroy: () => {
      state.seq++;
      root.replaceChildren();
    },
  };
};

export default { card: mount('card'), node: mount('node'), detail: mount('detail') };
