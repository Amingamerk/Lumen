import { untrack } from 'svelte';
import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import type { TrackRow } from '../ipc';
import { pagesCovering } from '../virtual';

/** Rows asked for at a time. Rust caps a slice at 200. */
export const PAGE_SIZE = 50;
/** Pages kept for scrolling back. More are held only if one window needs them. */
export const MAX_PAGES = 6;

/** Some consecutive rows of a list, as Rust hands them out. */
interface Slice<Row> {
  total: number;
  tracks: Row[];
}

/**
 * The part of one Collection's Tracks the UI holds. The whole list stays in Rust;
 * this asks for the pages the list is showing and keeps the last few.
 */
export class TrackWindow<Row = TrackRow> {
  /** How many Tracks the Collection has, once Rust has said. */
  total = $state.raw<number | null>(null);

  readonly #load: (offset: number, limit: number) => Promise<Slice<Row>>;
  readonly #pages = new SvelteMap<number, Row[]>();
  /** The numbers of the held pages, the longest unused first. */
  #used: number[] = [];
  #pending: number[] = [];
  #wanted: number[] = [];
  /** Pages that changed while they were on their way. */
  readonly #stale = new SvelteSet<number>();

  /** `total` is the length already known, so the list keeps it while loading. */
  constructor(
    load: (offset: number, limit: number) => Promise<Slice<Row>>,
    total: number | null = null,
  ) {
    this.#load = load;
    this.total = total;
  }

  /** The Track at this position, if its page is here. */
  row(position: number): Row | undefined {
    return this.#pages.get(Math.floor(position / PAGE_SIZE))?.[position % PAGE_SIZE];
  }

  /**
   * Makes sure the rows from `start` up to `end` are here or on their way. Cheap
   * to call on every scroll: nothing happens until the window reaches other pages.
   */
  show(start: number, end: number): void {
    const total = this.total;
    // The first page also says how long the list is.
    const wanted =
      total === null ? [0] : pagesCovering({ start, end: Math.min(end, total) }, PAGE_SIZE);
    if (wanted.join() === this.#wanted.join()) return;
    this.#wanted = wanted;

    for (const page of wanted) {
      if (this.#used.includes(page)) this.#touch(page);
      else if (!this.#pending.includes(page)) void this.#fetch(page);
    }
  }

  /**
   * Says the rows have changed: the ones in view are asked for again and stay
   * until the answers come. The others are dropped.
   */
  refresh(): void {
    for (const page of this.#used) {
      if (!this.#wanted.includes(page)) this.#pages.delete(page);
    }
    this.#used = this.#used.filter((page) => this.#wanted.includes(page));
    // A list that was empty shows no page, so the first one says if it still is.
    for (const page of this.#wanted.length > 0 ? this.#wanted : [0]) {
      if (this.#pending.includes(page)) this.#stale.add(page);
      else void this.#fetch(page);
    }
  }

  async #fetch(page: number) {
    this.#pending.push(page);
    try {
      const slice = await this.#load(page * PAGE_SIZE, PAGE_SIZE);
      this.#keep(page, slice.tracks);
      this.total = slice.total;
    } catch {
      // The loader reports it. The page is asked for again when the window next
      // moves onto it, never in a loop.
    } finally {
      this.#pending = this.#pending.filter((other) => other !== page);
      if (this.#stale.delete(page)) void this.#fetch(page);
    }
  }

  #touch(page: number) {
    this.#used = [...this.#used.filter((other) => other !== page), page];
  }

  #keep(page: number, held: Row[]) {
    this.#pages.set(page, held);
    this.#touch(page);
    while (this.#used.length > MAX_PAGES) {
      const spare = this.#used.find((other) => !this.#wanted.includes(other));
      if (spare === undefined) break;
      this.#used = this.#used.filter((other) => other !== spare);
      this.#pages.delete(spare);
    }
  }
}

/**
 * For windows that replace one another as a list changes. Each is made with the
 * length the one before it had, so the list on screen does not collapse, and
 * lose its scroll position, while the new length is on its way.
 */
export function successiveWindows<Row = TrackRow>() {
  let last: TrackWindow<Row> | undefined;
  return (make: (total: number | null) => TrackWindow<Row>): TrackWindow<Row> => {
    // Untracked, or the new length arriving would replace the window again. A
    // length of 0 is not passed on: such a window would never ask for a row.
    const total = untrack(() => last?.total) || null;
    last = make(total);
    return last;
  };
}
