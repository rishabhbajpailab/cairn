// One transient message at a time, optionally with an action (usually Undo).
export interface Toast {
  id: number;
  message: string;
  error?: boolean;
  action?: { label: string; run: () => void | Promise<void> };
}

export const toasts = $state<{ current: Toast | null }>({ current: null });

let seq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

export function toast(message: string, action?: Toast['action'], ms = action ? 8000 : 4000) {
  clearTimeout(timer);
  const t = { id: ++seq, message, action };
  toasts.current = t;
  timer = setTimeout(() => dismiss(t.id), ms);
}

export function toastError(err: unknown) {
  clearTimeout(timer);
  const t = { id: ++seq, message: err instanceof Error ? err.message : String(err), error: true };
  toasts.current = t;
  timer = setTimeout(() => dismiss(t.id), 8000);
}

export function dismiss(id?: number) {
  if (id === undefined || toasts.current?.id === id) toasts.current = null;
}
