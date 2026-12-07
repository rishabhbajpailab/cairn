// Renderers for `hold-that-thought` (ADR 0006): a parked thought, what you were doing when
// you had it, and when it comes back. No `editor`: the web app's schema form edits it.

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

function ago(iso, now) {
  const days = Math.floor((now - new Date(iso)) / DAY);
  if (days <= 0) return 'parked today';
  if (days === 1) return 'parked yesterday';
  if (days < 30) return `parked ${days} days ago`;
  return `parked ${new Date(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}`;
}

function back(item, now) {
  const p = item.payload;
  if (p.resurface === false) return { text: 'won’t resurface', tone: '' };
  if (!p.snoozed_until) return { text: 'resurfaces in the digest', tone: '' };
  const at = new Date(p.snoozed_until);
  if (at <= now) return { text: 'back now', tone: 'hot' };
  const days = Math.ceil((at - now) / DAY);
  return { text: days <= 1 ? 'back tomorrow' : `back in ${days} days`, tone: '', title: at.toLocaleString() };
}

function render(root, item, ctx, mode) {
  root.replaceChildren();
  const now = new Date();
  const p = item.payload;
  if (mode !== 'detail') root.append(el('strong', {}, p.text ?? item.title));
  if (p.context && mode !== 'node') root.append(el('p', { class: 'cairn-quote' }, p.context));
  const b = back(item, now);
  root.append(
    el(
      'span',
      { class: 'cairn-row' },
      el('span', { class: `cairn-pill ${b.tone}`, ...(b.title ? { title: b.title } : {}) }, b.text),
      el('span', { class: 'cairn-meta small' }, ago(item.created_at, now)),
    ),
  );
  if (mode === 'detail' && item.lifecycle === 'active') {
    const act = (label, name) => el('button', { type: 'button', onclick: () => ctx.action(name) }, label);
    root.append(
      el(
        'div',
        { class: 'cairn-actions' },
        act('Bring back tomorrow', 'resurface_tomorrow'),
        act('Next week', 'resurface_next_week'),
        act('Done with it (archive)', 'archive'),
      ),
    );
  }
}

const mount = (mode) => (root, item, ctx) => {
  render(root, item, ctx, mode);
  return { update: (next) => render(root, next, ctx, mode), destroy: () => root.replaceChildren() };
};

export default { card: mount('card'), node: mount('node'), detail: mount('detail') };
