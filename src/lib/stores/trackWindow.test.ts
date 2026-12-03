import { afterEach, describe, expect, it, vi } from 'vitest';
import type { TrackSlice } from '../ipc';
import { deferred, trackSlice } from '../testing';
import {
  FIRST_RETRY_MS,
  MAX_PAGES,
  PAGE_SIZE,
  successiveWindows,
  TrackWindow,
} from './trackWindow.svelte';

/** A window over a list of `total` rows that records what it asks for. */
function setUp(total = 5000) {
  const asked: number[] = [];
  const answers = {
    next: (offset: number, limit: number): TrackSlice | Promise<TrackSlice> =>
      trackSlice(offset, limit, total),
  };
  const tracks = new TrackWindow(async (offset, limit) => {
    expect(limit).toBe(PAGE_SIZE);
    asked.push(offset);
    return answers.next(offset, limit);
  });
  /** Shows a window and lets the answers arrive. */
  const show = async (start: number, end = start + 20) => {
    tracks.show(start, end);
    await settled();
  };
  return { tracks, asked, answers, show };
}

const settled = () => new Promise((done) => setTimeout(done));

describe('TrackWindow', () => {
  it('knows nothing before a window is shown', () => {
    const { tracks, asked } = setUp();

    expect([tracks.total, tracks.row(0)]).toEqual([null, undefined]);
    expect(asked).toEqual([]);
  });

  it('asks for the first page to learn how long the list is', async () => {
    const { tracks, asked, show } = setUp();

    await show(0, 0);

    expect(asked).toEqual([0]);
    expect(tracks.total).toBe(5000);
    expect(tracks.row(0)?.title).toBe('Track 1');
    expect(tracks.row(PAGE_SIZE - 1)?.title).toBe(`Track ${PAGE_SIZE}`);
    expect(tracks.row(PAGE_SIZE)).toBeUndefined();
  });

  it('asks only for the pages the window covers', async () => {
    const { tracks, asked, show } = setUp();
    await show(0);

    await show(4980, 5000);

    expect(asked).toEqual([0, 4950]);
    expect(tracks.row(4999)?.title).toBe('Track 5000');
    expect(tracks.row(2500)).toBeUndefined();
  });

  it('fetches both pages of a window that straddles them', async () => {
    const { asked, show } = setUp();
    await show(0);

    await show(PAGE_SIZE * 3 - 5);

    expect(asked).toEqual([0, 100, 150]);
  });

  it('does not ask again while the window stays on the same pages', async () => {
    const { asked, show } = setUp();
    await show(0);

    for (let start = 0; start < 25; start++) await show(start);

    expect(asked).toEqual([0]);
  });

  it('does not ask again for a page that is still on its way', async () => {
    const { tracks, asked, answers, show } = setUp();
    await show(0);
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;

    tracks.show(100, 120);
    tracks.show(140, 160);
    tracks.show(100, 120);

    expect(asked).toEqual([0, 100, 150]);
  });

  it('keeps a page it has when the window comes back', async () => {
    const { asked, show } = setUp();
    await show(0);
    await show(200);

    await show(0);

    expect(asked).toEqual([0, 200]);
  });

  it('holds a bounded number of pages and drops the one unused longest', async () => {
    const { tracks, asked, show } = setUp();
    for (let page = 0; page < MAX_PAGES; page++) await show(page * PAGE_SIZE);
    await show(0);

    await show(MAX_PAGES * PAGE_SIZE);

    const held = Array.from({ length: 100 }, (_, page) => page).filter((page) =>
      tracks.row(page * PAGE_SIZE),
    );
    expect(held).toHaveLength(MAX_PAGES);
    expect(held).toContain(0);
    expect(held).not.toContain(1);

    await show(PAGE_SIZE);
    expect(asked.filter((offset) => offset === PAGE_SIZE)).toHaveLength(2);
  });

  it('never drops a page the current window needs', async () => {
    const { tracks, show } = setUp();
    await show(0);

    await show(0, (MAX_PAGES + 2) * PAGE_SIZE);

    expect(tracks.row(0)).toBeDefined();
    expect(tracks.row((MAX_PAGES + 2) * PAGE_SIZE - 1)).toBeDefined();
  });

  it('does not retry a failed page before its backoff when the window moves', async () => {
    const { tracks, asked, answers, show } = setUp();
    await show(0);
    answers.next = () => Promise.reject('catalog unavailable');
    await show(100);
    expect(asked).toEqual([0, 100]);
    expect(tracks.row(100)).toBeUndefined();

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    await show(101);

    expect(asked).toEqual([0, 100]);
    expect(tracks.row(100)).toBeUndefined();
  });

  it('does not ask again when the window has not moved', async () => {
    const { tracks, asked, answers, show } = setUp();
    await show(0);
    answers.next = () => Promise.reject('catalog unavailable');
    await show(100);

    for (let again = 0; again < 5; again++) await show(100);

    expect(asked).toEqual([0, 100]);
    expect(tracks.row(100)).toBeUndefined();
  });

  it('does not let repeated moves bypass a pending retry', async () => {
    const { asked, answers, show } = setUp();
    await show(0);
    answers.next = () => Promise.reject('catalog unavailable');

    for (const start of [100, 101, 102, 103]) await show(start);

    expect(asked).toEqual([0, 100]);
  });

  it('asks again for a page that failed while it was pushed out, when the window returns', async () => {
    const { tracks, asked, answers, show } = setUp();
    await show(0);
    answers.next = () => Promise.reject('catalog unavailable');
    await show(100);
    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    await show(0);

    await show(100);

    expect(asked).toEqual([0, 100]);
    expect(tracks.row(100)).toBeUndefined();
  });

  it('asks for nothing more of an empty list', async () => {
    const { tracks, asked, show } = setUp(0);

    await show(0);
    await show(0, 40);

    expect(asked).toEqual([0]);
    expect(tracks.total).toBe(0);
  });

  it('keeps the rows it has while it asks for them again', async () => {
    const { tracks, asked, answers, show } = setUp();
    await show(0);
    await show(200);
    await show(0);
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;

    tracks.refresh();

    expect(asked).toEqual([0, 200, 0]);
    expect(tracks.row(0)?.title).toBe('Track 1');
    // A page out of view is asked for again when the window comes back to it.
    expect(tracks.row(200)).toBeUndefined();
    slow.resolve(trackSlice(0, PAGE_SIZE, 5000));
  });

  it('asks once more for a page that changed while it was on its way', async () => {
    const { tracks, asked, answers } = setUp();
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;
    tracks.show(0, 20);

    tracks.refresh();
    tracks.refresh();
    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    slow.resolve(trackSlice(0, PAGE_SIZE, 5000));
    await settled();

    expect(asked).toEqual([0, 0]);
  });
});

describe('successiveWindows', () => {
  /** A maker of windows over a list whose length the test can change. */
  function setUpSuccessive(total: number) {
    const list = { total };
    const asked: number[] = [];
    const next = successiveWindows();
    const replace = () =>
      next(
        (known) =>
          new TrackWindow(async (offset, limit) => {
            asked.push(offset);
            return trackSlice(offset, limit, list.total);
          }, known),
      );
    return { list, asked, replace };
  }

  it('starts the first window knowing nothing', () => {
    const { replace } = setUpSuccessive(5000);

    expect(replace().total).toBeNull();
  });

  it('keeps the old total until the new one arrives, and asks for the rows in view', async () => {
    const { list, asked, replace } = setUpSuccessive(5000);
    replace().show(0, 20);
    await settled();
    list.total = 4999;

    const second = replace();

    expect(second.total).toBe(5000);
    second.show(300, 320);
    expect(asked).toEqual([0, 300]);
    await settled();
    expect(second.total).toBe(4999);
  });

  it('passes the total on through a window that never heard a new one', async () => {
    const { replace } = setUpSuccessive(5000);
    replace().show(0, 20);
    await settled();
    replace();

    expect(replace().total).toBe(5000);
  });

  it('does not keep the length of an empty list, so the next window asks', async () => {
    const { list, asked, replace } = setUpSuccessive(0);
    replace().show(0, 0);
    await settled();
    list.total = 1;

    const second = replace();
    second.show(0, 0);
    await settled();

    expect(asked).toEqual([0, 0]);
    expect(second.total).toBe(1);
  });
});

describe('TrackWindow retries', () => {
  afterEach(() => vi.useRealTimers());

  /** As `setUp`, with the clock under the test's control. */
  function setUpTimed() {
    vi.useFakeTimers();
    const set = setUp();
    const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms);
    return { ...set, wait };
  }

  it('asks again by itself after a pause, for a window that stays put', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(0, 0);
    await wait(0);
    expect(asked).toEqual([0]);

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    await wait(FIRST_RETRY_MS - 1);
    expect(asked).toEqual([0]);
    await wait(1);

    expect(asked).toEqual([0, 0]);
    expect(tracks.total).toBe(5000);
    expect(tracks.row(0)?.title).toBe('Track 1');
  });

  it('backs off range changes within a failing page', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    tracks.show(0, 0);
    await wait(0);
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(100, 120);
    await wait(0);

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    tracks.show(101, 121);
    await wait(0);
    expect(asked).toEqual([0, 100]);

    await wait(FIRST_RETRY_MS - 1);
    expect(asked).toEqual([0, 100]);
    await wait(1);

    expect(asked).toEqual([0, 100, 100]);
    expect(tracks.row(100)?.title).toBe('Track 101');
  });

  it('clears a stale backoff timer after a page succeeds', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(0, 0);
    await wait(0);
    await wait(FIRST_RETRY_MS);

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    tracks.refresh();
    await wait(0);
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.refresh();
    await wait(0);
    const afterFailure = asked.length;

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    await wait(FIRST_RETRY_MS - 1);
    expect(asked).toHaveLength(afterFailure);
    await wait(1);

    expect(asked).toHaveLength(afterFailure + 1);
  });

  it('waits longer after each failure and stops asking once the page arrives', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(0, 0);
    await wait(0);

    await wait(FIRST_RETRY_MS);
    expect(asked).toHaveLength(2);
    await wait(FIRST_RETRY_MS);
    expect(asked).toHaveLength(2);
    await wait(FIRST_RETRY_MS);
    expect(asked).toHaveLength(3);

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    await wait(FIRST_RETRY_MS * 4);
    expect(asked).toHaveLength(4);
    await wait(FIRST_RETRY_MS * 100);

    expect(asked).toHaveLength(4);
    expect(tracks.row(0)).toBeDefined();
  });

  it('does not run two retries at once for one page', async () => {
    const { tracks, answers, asked, wait } = setUpTimed();
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(0, 0);
    await wait(0);
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;

    await wait(FIRST_RETRY_MS);
    await wait(FIRST_RETRY_MS * 10);

    expect(asked).toEqual([0, 0]);
    slow.resolve(trackSlice(0, PAGE_SIZE, 5000));
  });

  it('stops asking when told to, and asks again when shown again', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.show(0, 0);
    await wait(0);

    tracks.stop();
    await wait(FIRST_RETRY_MS * 100);
    expect(asked).toEqual([0]);

    answers.next = (offset, limit) => trackSlice(offset, limit, 5000);
    tracks.show(0, 0);
    await wait(FIRST_RETRY_MS * 2);

    expect(asked).toEqual([0, 0]);
    expect(tracks.row(0)).toBeDefined();
  });

  it('does not start asking again if it was stopped while a request was on its way', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;
    tracks.show(0, 0);
    tracks.stop();

    slow.reject('catalog unavailable');
    await wait(FIRST_RETRY_MS * 100);

    expect(asked).toEqual([0]);
  });

  it('asks again for rows in view whose refresh failed, and keeps the old ones meanwhile', async () => {
    const { tracks, asked, answers, wait } = setUpTimed();
    tracks.show(0, 20);
    await wait(0);
    answers.next = () => Promise.reject('catalog unavailable');
    tracks.refresh();
    await wait(0);
    expect(tracks.row(0)?.title).toBe('Track 1');

    answers.next = (offset, limit) => {
      const slice = trackSlice(offset, limit, 5000);
      return { ...slice, tracks: slice.tracks.map((row) => ({ ...row, title: `New ${row.title}` })) };
    };
    await wait(FIRST_RETRY_MS);

    expect(asked).toEqual([0, 0, 0]);
    expect(tracks.row(0)?.title).toBe('New Track 1');
  });
});

describe('successiveWindows keeping rows', () => {
  function setUpKept() {
    const answers = {
      next: (offset: number, limit: number): TrackSlice | Promise<TrackSlice> =>
        trackSlice(offset, limit, 5000),
    };
    const next = successiveWindows();
    const replace = (key?: string) =>
      next(
        (known) => new TrackWindow(async (offset, limit) => answers.next(offset, limit), known),
        key,
      );
    return { answers, replace };
  }

  it('shows the rows of the window before until the new ones arrive', async () => {
    const { answers, replace } = setUpKept();
    const first = replace();
    first.show(0, 20);
    await settled();
    const slow = deferred<TrackSlice>();
    answers.next = () => slow.promise;

    const second = replace();
    second.show(0, 20);

    expect(second.row(0)?.title).toBe('Track 1');
    slow.resolve(trackSlice(0, PAGE_SIZE, 5000));
    await settled();
    expect(second.row(0)).toBeDefined();
  });

  it('puts the new rows in place of the old ones when they arrive', async () => {
    const { answers, replace } = setUpKept();
    replace().show(0, 20);
    await settled();
    answers.next = (offset, limit) => {
      const slice = trackSlice(offset, limit, 5000);
      return { ...slice, tracks: slice.tracks.map((row) => ({ ...row, title: 'Changed' })) };
    };

    const second = replace();
    second.show(0, 20);
    await settled();

    expect(second.row(0)?.title).toBe('Changed');
  });

  it('asks for the pages it inherited rows of, as the rows may be out of date', async () => {
    const { answers, replace } = setUpKept();
    replace().show(0, 20);
    await settled();
    const asked: number[] = [];
    answers.next = (offset, limit) => {
      asked.push(offset);
      return trackSlice(offset, limit, 5000);
    };

    replace().show(0, 20);

    expect(asked).toEqual([0]);
  });

  it('keeps nothing of another list', async () => {
    const { replace } = setUpKept();
    replace('one').show(0, 20);
    await settled();

    const other = replace('two');

    expect([other.total, other.row(0)]).toEqual([null, undefined]);
  });
});
