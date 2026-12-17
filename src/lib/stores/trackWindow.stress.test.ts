import { afterEach, describe, expect, it, vi } from 'vitest';
import type { TrackRow } from '../ipc';
import { deferred } from '../testing';
import { FIRST_RETRY_MS, MAX_PAGES, PAGE_SIZE, TrackWindow } from './trackWindow.svelte';

const TOTAL_TRACKS = 10_000;
const TOTAL_PAGES = Math.ceil(TOTAL_TRACKS / PAGE_SIZE);
const LONGEST_RETRY_MS = 30_000;

function makeRow(index: number): TrackRow {
  return {
    id: `track-${index}`,
    title: `Song ${index}`,
    artists: ['Artist'],
    album: 'Album',
    durationMs: 180_000,
    hasArt: false,
    sources: [{ source: 'youtube', badge: 'YT' }],
  };
}

/** Deterministic PRNG (mulberry32) so 30% failure injection never flakes. */
function makeRng(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function heldPageCount(win: TrackWindow): number {
  let count = 0;
  for (let page = 0; page < TOTAL_PAGES; page += 1) {
    if (win.row(page * PAGE_SIZE) !== undefined) count += 1;
  }
  return count;
}

describe('TrackWindow stress', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('survives 500 rapid jumps across 10k tracks with 30% failures, refresh, and stop() mid-flight', async () => {
    vi.useFakeTimers();
    const rand = makeRng(42);
    let stopped = false;
    let fetchesAfterStop = 0;

    const win = new TrackWindow(async (offset, limit) => {
      if (stopped) fetchesAfterStop += 1;
      // 30% failure rate
      if (rand() < 0.3) throw new Error(`slice failed at ${offset}`);
      const end = Math.min(offset + limit, TOTAL_TRACKS);
      const tracks: TrackRow[] = [];
      for (let i = offset; i < end; i += 1) tracks.push(makeRow(i));
      return { total: TOTAL_TRACKS, tracks };
    }, TOTAL_TRACKS);

    const visibleRows = 30;
    const maxVisiblePages = Math.ceil(visibleRows / PAGE_SIZE) + 1;

    for (let jump = 0; jump < 500; jump += 1) {
      const start = Math.floor(rand() * (TOTAL_TRACKS - visibleRows));
      win.show(start, start + visibleRows);
      if (jump % 25 === 0) win.refresh();
      if (jump % 10 === 0) await Promise.resolve();
      expect(heldPageCount(win)).toBeLessThanOrEqual(MAX_PAGES + maxVisiblePages);
    }

    // Flush microtasks and test stop() mid-flight with a pending stale page.
    await vi.advanceTimersByTimeAsync(0);
    expect(heldPageCount(win)).toBeLessThanOrEqual(MAX_PAGES + maxVisiblePages);

    stopped = true;
    win.stop();
    expect(vi.getTimerCount()).toBe(0);

    await vi.advanceTimersByTimeAsync(LONGEST_RETRY_MS * 2);
    expect(fetchesAfterStop).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('does not resurrect a stale in-flight page after stop() is called', async () => {
    vi.useFakeTimers();
    const inFlight = deferred<{ total: number; tracks: TrackRow[] }>();
    let callCount = 0;

    const win = new TrackWindow((offset) => {
      callCount += 1;
      if (callCount === 1) return inFlight.promise;
      return Promise.resolve({ total: TOTAL_TRACKS, tracks: [makeRow(offset)] });
    }, TOTAL_TRACKS);

    win.show(0, 20);
    expect(callCount).toBe(1);

    // Mark page 0 stale while in flight, then stop before it settles.
    win.refresh();
    win.stop();

    inFlight.resolve({ total: TOTAL_TRACKS, tracks: [makeRow(0)] });
    await Promise.resolve();
    await Promise.resolve();

    expect(callCount).toBe(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('caps exponential retry backoff at LONGEST_RETRY_MS and cleans up timers on stop()', async () => {
    vi.useFakeTimers();
    let attempts = 0;

    const win = new TrackWindow(async () => {
      attempts += 1;
      throw new Error('offline');
    }, TOTAL_TRACKS);

    win.show(0, 20);
    await Promise.resolve();
    expect(attempts).toBe(1);

    const expectedDelays = [
      FIRST_RETRY_MS,
      FIRST_RETRY_MS * 2,
      FIRST_RETRY_MS * 4,
      FIRST_RETRY_MS * 8,
      FIRST_RETRY_MS * 16,
      LONGEST_RETRY_MS,
      LONGEST_RETRY_MS,
    ];

    for (const delay of expectedDelays) {
      const before = attempts;
      await vi.advanceTimersByTimeAsync(delay - 1);
      expect(attempts).toBe(before);
      await vi.advanceTimersByTimeAsync(1);
      expect(attempts).toBe(before + 1);
    }

    expect(vi.getTimerCount()).toBe(1);
    win.stop();
    expect(vi.getTimerCount()).toBe(0);
  });
});
