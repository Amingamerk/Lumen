// Notices the user has closed. Only the window remembers this: Rust's state is
// untouched, and the next start shows them again.
import { getContext, setContext } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import type { GateView, SessionCheck } from './ipc';

export class Dismissals {
  /** What each closed notice was about. */
  readonly #closed = new SvelteMap<string, string>();

  has(key: string, cause: string): boolean {
    return this.#closed.get(key) === cause;
  }

  close(key: string, cause: string): void {
    this.#closed.set(key, cause);
  }

  /** Forgets a closed notice once its cause is no longer the one it was closed for. */
  keep(key: string, cause: string | null): void {
    if (this.#closed.has(key) && this.#closed.get(key) !== cause) this.#closed.delete(key);
  }
}

const KEY = Symbol('dismissals');

/** Held above the pages, so a closed notice stays closed when they are rebuilt. */
export function provideDismissals(): Dismissals {
  return setContext(KEY, new Dismissals());
}

/** Its own, where nothing provides one. */
export function useDismissals(): Dismissals {
  return getContext<Dismissals | undefined>(KEY) ?? new Dismissals();
}

/** What a gate or check notice is about; `null` while the service is not held back. */
export function gateCause(gate: GateView | undefined, check?: SessionCheck): string | null {
  if (gate?.state === 'paused') return `paused:${gate.reason}`;
  if (gate?.state === 'coolingDown') return `coolingDown:${gate.untilMs}`;
  if (check === 'offline' || check === 'unexpected') return `check:${check}`;
  return null;
}

/** Attachment: Escape from anywhere inside the notice closes it. */
export function escapeCloses(close: () => void) {
  return (node: HTMLElement) => {
    const onkeydown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.stopPropagation();
      close();
    };
    node.addEventListener('keydown', onkeydown);
    return () => node.removeEventListener('keydown', onkeydown);
  };
}
