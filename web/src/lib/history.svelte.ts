// Undo and redo from the server's ops log (docs/data-model.md § Undo and redo). The header's
// buttons and Ctrl/Cmd+Z, Shift+Ctrl/Cmd+Z (or Ctrl+Y) use this. Every user change made
// anywhere (this tab, another tab, a script with a write token) is on the same stack.
import { api } from './api';
import { subscribe } from './live';
import { toast, toastError } from './toast.svelte';
import type { HistoryState } from './types';

export const history = $state<HistoryState & { busy: boolean }>({ undo: null, redo: null, busy: false });

export async function refreshHistory() {
  try {
    const h = await api.history();
    history.undo = h.undo;
    history.redo = h.redo;
  } catch {
    /* not fatal: the buttons just stay as they were */
  }
}

async function step(dir: 'undo' | 'redo') {
  if (history.busy) return;
  history.busy = true;
  try {
    // Read the stacks first: live updates can lag, and the shortcut can't wait for them.
    await refreshHistory();
    const top = history[dir];
    if (!top) return toast(dir === 'undo' ? 'Nothing to undo.' : 'Nothing to redo.');
    const r = await (dir === 'undo' ? api.undo(top.batch) : api.redo(top.batch));
    toast(`${dir === 'undo' ? 'Undid' : 'Redid'}: ${r.summary}.`);
  } catch (e) {
    toastError(e);
  } finally {
    history.busy = false;
    await refreshHistory();
  }
}

export const undo = () => step('undo');
export const redo = () => step('redo');

/** Text fields keep the browser's own undo. */
function typing(t: EventTarget | null): boolean {
  const el = t as HTMLElement | null;
  return !!el?.closest?.('input, textarea, select, [contenteditable=""], [contenteditable="true"]');
}

function onkey(e: KeyboardEvent) {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || typing(e.target)) return;
  const k = e.key.toLowerCase();
  if (k === 'z' && !e.shiftKey) {
    e.preventDefault();
    undo();
  } else if ((k === 'z' && e.shiftKey) || (k === 'y' && !e.metaKey)) {
    e.preventDefault();
    redo();
  }
}

/** Start following the stacks: call once from App (returns the cleanup). */
export function startHistory(): () => void {
  refreshHistory();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const off = subscribe(() => {
    clearTimeout(timer);
    timer = setTimeout(refreshHistory, 300);
  });
  addEventListener('keydown', onkey);
  return () => {
    clearTimeout(timer);
    off();
    removeEventListener('keydown', onkey);
  };
}
