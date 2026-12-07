// Lifecycle changes shared by the detail panel, the inbox's bulk bar and the canvas, each
// with an Undo. "Delete" in the UI is always a move to trash: only GC purges, and only once
// the trash retention has passed (docs/lifecycle-gc.md).
import { api } from './api';
import { toast, toastError } from './toast.svelte';
import type { Item, Lifecycle } from './types';

const VERB: Record<Lifecycle, string> = { active: 'Restored', archived: 'Archived', trashed: 'Moved to trash' };

export async function setLifecycle(items: Pick<Item, 'id' | 'lifecycle'>[], to: Lifecycle): Promise<boolean> {
  const targets = items.filter((i) => i.lifecycle !== to);
  if (!targets.length) return true;
  try {
    await Promise.all(targets.map((i) => api.lifecycle(i.id, to)));
  } catch (e) {
    toastError(e);
    return false;
  }
  const what = targets.length === 1 ? '1 item' : `${targets.length} items`;
  toast(`${VERB[to]}: ${what}.`, {
    label: 'Undo',
    run: async () => {
      try {
        await Promise.all(targets.map((i) => api.lifecycle(i.id, i.lifecycle)));
        toast('Undone.');
      } catch (e) {
        toastError(e);
      }
    },
  });
  return true;
}
