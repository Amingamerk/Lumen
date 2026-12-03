import { fireEvent, render, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { trackSlice } from '../testing';
import { TrackWindow } from '../stores/trackWindow.svelte';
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
});
