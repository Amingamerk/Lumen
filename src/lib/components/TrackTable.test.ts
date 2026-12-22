import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { trackSlice } from '../testing';
import WithSwitch from '../testing/WithSwitch.svelte';
import { TrackWindow, trackList } from '../stores/trackWindow.svelte';
import TrackTable from './TrackTable.svelte';

const ROW = 56;
const VIEWPORT = 10 * ROW;

/** A table in a scroller of its own, which the test scrolls by hand. */
function setUp(total: number, known: number | null = total) {
  const asked: number[] = [];
  const tracks = new TrackWindow(async (offset, limit) => {
    asked.push(offset);
    return trackSlice(offset, limit, total);
  }, known);
  const scroller = document.createElement('div');
  scroller.setAttribute('data-scroller', '');
  document.body.append(scroller);
  const view = render(TrackTable, {
    target: scroller,
    props: { tracks, labelledby: 'heading', onplay: () => {} },
  });
  Object.defineProperty(scroller, 'clientHeight', { value: VIEWPORT, configurable: true });
  const body = within(scroller).getAllByRole('rowgroup')[1];
  const scrollTo = async (scrolled: number) => {
    body.getBoundingClientRect = () => new DOMRect(0, -scrolled);
    await fireEvent.scroll(scroller);
  };
  const rows = () =>
    within(scroller)
      .queryAllByRole('row')
      .filter((row) => row.getAttribute('aria-rowindex') !== '1');
  return { asked, scrollTo, rows, scroller, unmount: () => view.unmount(), tracks };
}

describe('TrackTable', () => {
  it('draws no rows and asks for none when the list is far shorter than the scroll position', async () => {
    const { asked, scrollTo, rows, scroller } = setUp(100);

    await scrollTo(4000 * ROW);

    expect(rows()).toHaveLength(0);
    // Only the page the table opened on.
    expect(asked).toEqual([0]);
    expect(within(scroller).getByRole('table').getAttribute('aria-rowcount')).toBe('101');
  });

  it('stops asking for a window when its table unmounts', async () => {
    const { tracks, unmount } = setUp(100);
    const stop = vi.spyOn(tracks, 'stop');

    unmount();

    expect(stop).toHaveBeenCalledOnce();
  });

  it('draws the last rows once the scroll position is back within the list', async () => {
    const { asked, scrollTo, rows, scroller } = setUp(100);
    await scrollTo(4000 * ROW);

    await scrollTo(100 * ROW - VIEWPORT);

    expect(await within(scroller).findByText('Track 100')).toBeTruthy();
    expect(asked).toEqual([0, 50]);
    expect(rows().length).toBeGreaterThan(0);
  });

  it.each([
    [true, 'Spotify playback is off'],
    [false, 'Not matched yet'],
  ])('says why a song with no match is greyed out, switched off: %s', async (off, label) => {
    const tracks = new TrackWindow(async (offset, limit) => {
      const slice = trackSlice(offset, limit, 1);
      return { ...slice, tracks: slice.tracks.map((row) => ({ ...row, unmatched: true })) };
    }, 1);
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    render(WithSwitch, {
      target: scroller,
      props: { off, component: TrackTable, props: { tracks, labelledby: 'heading', onplay: () => {} } },
    });

    await waitFor(() => expect(scroller.querySelector('[data-unmatched]')?.textContent).toContain(label));
    expect(scroller.querySelector('[title^="Turn it on in Settings"]') !== null).toBe(off);
    scroller.remove();
  });

  it.each([
    [Date.UTC(2026, 0, 2, 12), 1],
    [undefined, 0],
  ])('shows a date column only once a row says when it was added: %s', async (addedAt, headers) => {
    const tracks = new TrackWindow(async (offset, limit) => {
      const slice = trackSlice(offset, limit, 1);
      return { ...slice, tracks: slice.tracks.map((row) => ({ ...row, addedAt })) };
    }, 1);
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    render(TrackTable, {
      target: scroller,
      props: { tracks, labelledby: 'heading', onplay: () => {} },
    });

    await within(scroller).findByText('Track 1');

    await waitFor(() =>
      expect(within(scroller).queryAllByRole('columnheader', { name: 'Date added' })).toHaveLength(
        headers,
      ),
    );
    scroller.remove();
  });

  it('opens context menu on right-click on a track row', async () => {
    const tracks = new TrackWindow(async (offset, limit) => trackSlice(offset, limit, 1), 1);
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    render(TrackTable, {
      target: scroller,
      props: { tracks, labelledby: 'heading', onplay: () => {}, onqueue: () => {} },
    });

    const row = await within(scroller).findByRole('row', { name: /Track 1/ });
    await fireEvent.contextMenu(row);
    expect(within(scroller).getByRole('menu', { name: 'Track 1' })).toBeTruthy();
    expect(within(scroller).getByRole('menuitem', { name: 'Play next' })).toBeTruthy();
    scroller.remove();
  });

  it('numbers a filtered row only once it is known', async () => {
    const tracks = { total: 2, row: () => undefined, show: () => {}, stop: () => {} };
    const { rerender } = render(TrackTable, {
      tracks,
      labelledby: 'heading',
      compact: true,
      onplay: () => {},
    });
    const numbers = () =>
      [...document.querySelectorAll('.track-number')].map((cell) => cell.textContent?.trim());
    expect(numbers()).toEqual(['1', '2']);

    await rerender({ filtered: true });

    expect(numbers()).toEqual(['', '']);
  });

  it('lists plain rows, all drawn and slim, in compact mode', async () => {
    const rows = trackSlice(0, 12, 12).tracks;
    const onplay = vi.fn();
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    render(TrackTable, {
      target: scroller,
      props: { tracks: trackList(rows), labelledby: 'heading', compact: true, onplay },
    });

    // No column names, and every row is in the DOM though the viewport is empty.
    expect(within(scroller).queryAllByRole('columnheader')).toHaveLength(0);
    expect(within(scroller).getAllByRole('row')).toHaveLength(12);
    expect(within(scroller).getByRole('table').getAttribute('aria-rowcount')).toBe('12');

    await fireEvent.click(within(scroller).getAllByRole('button', { name: /^Play Track 3 by / })[0]);
    expect(onplay).toHaveBeenCalledWith(2, undefined, rows[2]);
    scroller.remove();
  });

  it('has no "Play on" menu items when told the source is ignored', async () => {
    const row = {
      ...trackSlice(0, 1, 1).tracks[0],
      sources: [
        { source: 'youtube' as const, badge: 'YT' as const },
        { source: 'soundcloud' as const, badge: 'SC' as const },
      ],
    };
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    const view = render(TrackTable, {
      target: scroller,
      props: { tracks: trackList([row]), labelledby: 'heading', compact: true, onplay: () => {} },
    });
    await fireEvent.contextMenu(within(scroller).getByRole('row'));
    expect(within(scroller).queryAllByRole('menuitem', { name: /^Play on/ }).length).toBeGreaterThan(0);
    view.unmount();

    render(TrackTable, {
      target: scroller,
      props: {
        tracks: trackList([row]),
        labelledby: 'heading',
        compact: true,
        bySource: false,
        onplay: () => {},
        onqueue: () => {},
      },
    });
    await fireEvent.contextMenu(within(scroller).getByRole('row'));
    expect(within(scroller).getByRole('menu')).toBeTruthy();
    expect(within(scroller).queryAllByRole('menuitem', { name: /^Play on/ })).toHaveLength(0);
    scroller.remove();
  });

  it('updates a compact list when it shrinks', async () => {
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    const view = render(TrackTable, {
      target: scroller,
      props: {
        tracks: trackList(trackSlice(0, 12, 12).tracks),
        labelledby: 'heading',
        compact: true,
        onplay: () => {},
      },
    });
    expect(within(scroller).getAllByRole('row')).toHaveLength(12);

    await view.rerender({ tracks: trackList(trackSlice(0, 6, 6).tracks) });

    expect(within(scroller).getAllByRole('row')).toHaveLength(6);
    expect(within(scroller).getByRole('table').getAttribute('aria-rowcount')).toBe('6');
    scroller.remove();
  });
});
