// What the pages in the history looked like when they were left: how far down
// they were scrolled, and the choices a page made on itself. The main frame
// provides it, in memory only; Rust names the history entries.
import { getContext, setContext } from 'svelte';

/** Rust keeps fifty places each way, so no more can be gone back to. */
export const KEPT_PLACES = 101;

interface Place {
  scroll?: number;
  view?: unknown;
}

export class PageMemory {
  readonly #places = new Map<number, Place>();
  /** The highest entry shown; Rust numbers new places upwards. */
  #newest = 0;

  constructor(readonly entry: () => number | undefined) {}

  get(entry: number | undefined): Place | undefined {
    return entry === undefined ? undefined : this.#places.get(entry);
  }

  /**
   * The page went from the entry `left` to `next`. A new page with nothing
   * `ahead` dropped what was ahead of `left`, so that is forgotten here too.
   */
  show(left: number | undefined, next: number | undefined, ahead: boolean): void {
    if (next === undefined || next <= this.#newest) return;
    this.#newest = next;
    if (ahead || left === undefined) return;
    for (const entry of this.#places.keys()) {
      if (entry > left) this.#places.delete(entry);
    }
  }

  /** Adds to what is known of `entry`; the one kept longest ago goes first. */
  keep(entry: number | undefined, place: Place): void {
    if (entry === undefined) return;
    const known = this.#places.get(entry);
    this.#places.delete(entry);
    this.#places.set(entry, { ...known, ...place });
    if (this.#places.size > KEPT_PLACES) {
      const [oldest] = this.#places.keys();
      this.#places.delete(oldest);
    }
  }
}

const KEY = Symbol('page-memory');

/** Call from the component that holds the pages. */
export function providePageMemory(entry: () => number | undefined): PageMemory {
  const memory = new PageMemory(entry);
  setContext(KEY, memory);
  return memory;
}

/**
 * Call while a page is created: what it kept at this history entry, and the way
 * to keep it anew. Outside a main frame nothing is kept.
 */
export function useKeptView<T>(): { kept: T | undefined; keep: (view: T) => void } {
  const memory = getContext<PageMemory | undefined>(KEY);
  const entry = memory?.entry();
  return {
    kept: memory?.get(entry)?.view as T | undefined,
    keep: (view) => memory?.keep(entry, { view }),
  };
}
