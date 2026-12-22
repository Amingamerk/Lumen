import type { TrackRow } from '../ipc';
import { PAGE_SIZE, TrackWindow } from './trackWindow.svelte';

/** Asks Rust for some of the rows a filter leaves of a list. */
export type Load = (offset: number, limit: number) => Promise<{ total: number; tracks: TrackRow[] }>;

/** The rows `text` left of the list `list`. */
export interface Found {
  list: string;
  text: string;
  tracks: TrackWindow;
}

/**
 * What a list's filter box shows. One question is out at a time: what is typed
 * meanwhile waits, only the latest of it, and an answer that is out of date by
 * the time it comes is dropped.
 */
export class ListFind {
  /** The latest answer, or `null` with no filter or before its first answer. */
  found = $state.raw<Found | null>(null);
  #next: { list: string; text: string; load: Load } | null = null;
  #busy = false;

  /** Shows what `text` leaves of `list`; asking again follows a changed list. */
  ask(list: string, text: string, load: Load): void {
    if (!text) {
      this.#next = null;
      this.found = null;
      return;
    }
    this.#next = { list, text, load };
    if (!this.#busy) void this.#run();
  }

  async #run(): Promise<void> {
    this.#busy = true;
    while (this.#next) {
      const asked = this.#next;
      // The loader says what went wrong.
      const first = await asked.load(0, PAGE_SIZE).catch(() => null);
      if (this.#next !== asked) continue;
      this.#next = null;
      // Matches of another text, or of the list as it was, could be played or
      // removed as if they were these: none are shown until a search works.
      if (!first) {
        this.found = null;
        continue;
      }
      const rows = new TrackWindow(asked.load, first.total);
      const before = this.found;
      // The same question about a changed list: rows further down stay on
      // screen until theirs arrive.
      if (before?.list === asked.list && before.text === asked.text) rows.keepRowsOf(before.tracks);
      rows.seed(first);
      this.found = { list: asked.list, text: asked.text, tracks: rows };
    }
    this.#busy = false;
  }
}
