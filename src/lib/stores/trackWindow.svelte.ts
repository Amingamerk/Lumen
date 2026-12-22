import { untrack } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import type { TrackRow } from '../ipc';
import { pagesCovering } from '../virtual';

/** Rows asked for at a time. Rust caps a slice at 200. */
export const PAGE_SIZE = 50;
/** Pages kept for scrolling back. More are held only if one window needs them. */
export const MAX_PAGES = 6;
/** How long a page that failed waits before it is asked for again by itself. */
export const FIRST_RETRY_MS = 1000;
/** Each wait is twice the one before, up to this. */
const LONGEST_RETRY_MS = 30_000;

/** Some consecutive rows of a list, as Rust hands them out. */
interface Slice<Row> {
  total: number;
  tracks: Row[];
}

/** What a table needs from the rows it lists. */
export interface TrackList<Row = TrackRow> {
  /** How many rows the list has, once known. */
  readonly total: number | null;
  row(position: number): Row | undefined;
  show(start: number, end: number): void;
  stop(): void;
}

/** A list whose rows are all here already. */
export function trackList<Row = TrackRow>(items: readonly Row[]): TrackList<Row> {
  return {
    total: items.length,
    row: (position) => items[position],
    show: () => {},
    stop: () => {},
  };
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
  /** Pages waiting for a retry because their most recent request failed. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- private internal state, never read reactively
  readonly #failed = new Set<number>();
  #pending: number[] = [];
  #wanted: number[] = [];
  /** Pages that changed while they were on their way. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- private internal state, never read reactively
  readonly #stale = new Set<number>();
  /**
   * Pages to ask for again the next time the window reaches them: the ones whose
   * request failed, and rows taken over from the window before.
   */
  #due: number[] = [];
  /** What the window last showed, so a scroll that stays put asks for nothing. */
  #shown = '';
  #delay = FIRST_RETRY_MS;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** Whether nothing is looking, so a failure no longer sets a timer. */
  #stopped = false;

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
   * to call on every scroll: nothing happens until the window moves. A page that
   * failed is retried after its backoff, whether the window stays or moves.
   */
  show(start: number, end: number): void {
    this.#stopped = false;
    const total = this.total;
    // The first page also says how long the list is.
    const wanted =
      total === null ? [0] : pagesCovering({ start, end: Math.min(end, total) }, PAGE_SIZE);
    const shown = `${start}:${end}:${wanted.join()}`;
    if (shown === this.#shown) return;
    this.#shown = shown;
    this.#wanted = wanted;

    for (const page of wanted) {
      const held = this.#used.includes(page);
      if (held) this.#touch(page);
      if (!this.#pending.includes(page) && (!held || this.#due.includes(page))) {
        if (this.#failed.has(page)) this.#retryLater();
        else void this.#fetch(page);
      }
    }
  }

  /** Stops asking by itself. The next `show` starts again. */
  stop(): void {
    this.#stopped = true;
    this.#clearRetryTimer();
    this.#shown = '';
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
    this.#due = this.#due.filter((page) => this.#wanted.includes(page));
    for (const page of this.#inView()) {
      if (this.#pending.includes(page)) this.#stale.add(page);
      else void this.#fetch(page);
    }
  }

  /** Takes rows already asked for as the first page. */
  seed(first: Slice<Row>): void {
    this.#keep(0, first.tracks);
    this.total = first.total;
    this.#due = this.#due.filter((page) => page !== 0);
  }

  /**
   * Takes over the rows another window holds, to show until this one's own
   * arrive. Their pages are asked for again when the window reaches them.
   */
  keepRowsOf(before: TrackWindow<Row>): void {
    for (const [page, rows] of untrack(() => [...before.#pages])) {
      this.#pages.set(page, rows);
      this.#used.push(page);
      this.#due.push(page);
    }
  }

  /** The pages in view. A list that was empty shows none, so page 0 says if it still is. */
  #inView(): number[] {
    return this.#wanted.length > 0 ? this.#wanted : [0];
  }

  async #fetch(page: number) {
    this.#pending.push(page);
    try {
      const slice = await this.#load(page * PAGE_SIZE, PAGE_SIZE);
      this.#keep(page, slice.tracks);
      this.total = slice.total;
      this.#due = this.#due.filter((other) => other !== page);
      this.#failed.delete(page);
      this.#clearRetryTimer();
      this.#delay = FIRST_RETRY_MS;
      this.#retryLater();
    } catch {
      // The loader reports it. A retry waits for the backoff, even if the window
      // moves before then; the pause doubles each time, never in a loop.
      if (!this.#due.includes(page)) this.#due.push(page);
      this.#failed.add(page);
      this.#retryLater();
    } finally {
      this.#pending = this.#pending.filter((other) => other !== page);
      if (this.#stale.delete(page)) {
        if (this.#stopped) {
          if (!this.#due.includes(page)) this.#due.push(page);
        } else {
          void this.#fetch(page);
        }
      }
    }
  }

  #clearRetryTimer() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  #retryLater() {
    if (this.#stopped || this.#timer !== undefined) return;
    if (!this.#inView().some((page) => this.#failed.has(page))) return;
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      for (const page of this.#inView()) {
        if (this.#failed.has(page) && !this.#pending.includes(page)) void this.#fetch(page);
      }
    }, this.#delay);
    this.#delay = Math.min(this.#delay * 2, LONGEST_RETRY_MS);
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
 * lose its scroll position, while the new length is on its way, and shows the
 * rows the one before held until its own arrive. A different `key` is a
 * different list, of which nothing is kept.
 */
export function successiveWindows<Row = TrackRow>() {
  let last: TrackWindow<Row> | undefined;
  let lastKey: string | undefined;
  return (make: (total: number | null) => TrackWindow<Row>, key?: string): TrackWindow<Row> => {
    const before = key === lastKey ? last : undefined;
    // Untracked, or the new length or rows arriving would replace the window
    // again. A length of 0 is not passed on: such a window would never ask for a row.
    const total = untrack(() => before?.total) || null;
    last = make(total);
    lastKey = key;
    if (before) untrack(() => last?.keepRowsOf(before));
    return last;
  };
}
