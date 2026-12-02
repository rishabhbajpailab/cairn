// Hash routes: #/inbox, #/canvas, #/item/<id>. An open item is an overlay on top of the last
// view, so the browser's back button (or a phone's back gesture) closes it.
export type ViewName = 'inbox' | 'canvas';

export const route = $state<{ view: ViewName; item: string | null }>({ view: 'inbox', item: null });

let pushedItem = false;

function read() {
  const m = location.hash.match(/^#\/(inbox|canvas|item)(?:\/([0-9A-Za-z]+))?/);
  if (!m) {
    route.item = null;
    return;
  }
  if (m[1] === 'item' && m[2]) {
    route.item = m[2];
  } else {
    route.view = m[1] as ViewName;
    route.item = null;
  }
}

export function startRouting(): () => void {
  read();
  const on = () => {
    if (!location.hash.startsWith('#/item/')) pushedItem = false;
    read();
  };
  addEventListener('hashchange', on);
  return () => removeEventListener('hashchange', on);
}

export function go(view: ViewName) {
  pushedItem = false;
  location.hash = `#/${view}`;
}

export function openItem(id: string) {
  if (route.item === id) return;
  // Opening one item from another replaces the entry, so back always returns to the list.
  if (route.item) history.replaceState(null, '', `#/item/${id}`);
  else location.hash = `#/item/${id}`;
  pushedItem = true;
  route.item = id;
}

export function closeItem() {
  if (!route.item) return;
  if (pushedItem) {
    pushedItem = false;
    history.back();
  } else {
    history.replaceState(null, '', `#/${route.view}`);
    route.item = null;
  }
}
