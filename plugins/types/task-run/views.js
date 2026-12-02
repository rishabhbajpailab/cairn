// Minimal renderers for `task-run`. Replace with richer ones as the UI grows (ADR 0006).
// No `editor`: runs are written by the scheduler only, and the web app shows them read-only.

function render(root, item) {
  root.replaceChildren();
  const title = document.createElement('strong');
  title.textContent = item.payload.label ?? item.title;
  const meta = document.createElement('small');
  meta.className = 'cairn-meta';
  meta.textContent = `${item.payload.state}${item.payload.cost_usd != null ? ` · $${item.payload.cost_usd.toFixed(4)}` : ""}`;
  root.append(title, meta);
}

const mount = (root, item) => {
  render(root, item);
  return { update: (next) => render(root, next), destroy: () => root.replaceChildren() };
};

export default { card: mount, node: mount, detail: mount };
