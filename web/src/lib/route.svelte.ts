// Hash routes: #/inbox, #/table, #/canvas, #/board, #/integrations, #/item/<id>[/<id>…]. Open items form a stack of windows
// over the last view: opening a link from a window drills down (pushes), and the browser's
// back button or a phone's back gesture closes the top window, one level at a time.
export type ViewName = 'inbox' | 'table' | 'canvas' | 'board' | 'integrations';

export const route = $state<{ view: ViewName; stack: string[] }>({ view: 'inbox', stack: [] });

/** How many of the open windows we pushed as history entries (so `back` closes them). */
let pushed = 0;

const hashFor = (stack: string[]) => (stack.length ? `#/item/${stack.join('/')}` : `#/${route.view}`);

function read() {
  // Write-only: this runs inside App's effect, so it must not read `route` (a loop).
  const h = location.hash;
  const items = h.match(/^#\/item\/([0-9A-Za-z/]+)/);
  const stack = items ? items[1].split('/').filter(Boolean) : [];
  if (!items) {
    const m = h.match(/^#\/(inbox|table|canvas|board|integrations)/);
    if (m) route.view = m[1] as ViewName;
  }
  route.stack = stack;
  pushed = Math.min(pushed, stack.length);
}

export function startRouting(): () => void {
  read();
  addEventListener('hashchange', read);
  return () => removeEventListener('hashchange', read);
}

export function go(view: ViewName) {
  pushed = 0;
  route.view = view;
  location.hash = `#/${view}`;
}

/** Open an item in a new window on top. If it's already open, return to that window. */
export function openItem(id: string) {
  const at = route.stack.indexOf(id);
  if (at >= 0) return closeTo(at);
  const next = [...route.stack, id];
  location.hash = hashFor(next);
  pushed++;
  route.stack = next;
}

/** Close the top window. */
export function closeItem() {
  closeTo(route.stack.length - 2);
}

/** Windows with unsaved edits register here, so closing several at once still asks first. */
const dirty = new Map<string, () => boolean>();

export function guardUnsaved(id: string, isDirty: () => boolean): () => void {
  dirty.set(id, isDirty);
  return () => dirty.delete(id);
}

/** Close every window above `index` (-1 closes them all). */
export function closeTo(index: number) {
  const n = route.stack.length - 1 - index;
  if (n <= 0) return;
  const losing = route.stack.slice(index + 1).filter((id) => dirty.get(id)?.());
  if (losing.length && !confirm(losing.length === 1 ? 'Discard unsaved changes?' : `Discard unsaved changes in ${losing.length} windows?`)) return;
  const next = route.stack.slice(0, Math.max(0, index + 1));
  if (pushed >= n) {
    pushed -= n;
    history.go(-n);
  } else {
    pushed = Math.min(pushed, next.length);
    history.replaceState(null, '', hashFor(next));
  }
  route.stack = next;
}
