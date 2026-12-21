export type ToastKind = 'ok' | 'error';

export const toast = $state<{ message: string; kind: ToastKind; id: number }>({
  message: '',
  kind: 'ok',
  id: 0,
});

let timer: ReturnType<typeof setTimeout> | undefined;

export function showToast(message: string, kind: ToastKind = 'ok', ms = 4000): void {
  toast.message = message;
  toast.kind = kind;
  toast.id += 1;
  clearTimeout(timer);
  timer = setTimeout(() => {
    toast.message = '';
  }, ms);
}

/** One place that turns a failure into a toast, without ever echoing request data. */
export function reportError(action: string, error: unknown): void {
  const status = typeof error === 'object' && error && 'status' in error ? ` (${String(error.status)})` : '';
  showToast(`${action} failed${status}. Try again.`, 'error');
}
