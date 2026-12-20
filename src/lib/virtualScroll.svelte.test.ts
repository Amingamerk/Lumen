import { afterEach, describe, expect, it, vi } from 'vitest';
import { virtualScroll } from './virtualScroll.svelte';

/** A scroller and a list in it, `scrolled` px past the list's top. */
function page(viewport: number) {
  const scroller = document.createElement('div');
  const list = document.createElement('ul');
  scroller.append(list);
  let scrolled = 0;
  Object.defineProperty(scroller, 'clientHeight', { value: viewport });
  scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, viewport);
  list.getBoundingClientRect = () => new DOMRect(0, -scrolled, 800, 0);
  return {
    scroller,
    list,
    scrollTo: (to: number) => {
      scrolled = to;
      scroller.dispatchEvent(new Event('scroll'));
    },
  };
}

/** Resize observers that report once on `observe`, as a browser does. */
function observers() {
  const connected = new Set<() => void>();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      readonly #report: () => void;
      constructor(report: () => void) {
        this.#report = report;
      }
      observe() {
        connected.add(this.#report);
        this.#report();
      }
      disconnect() {
        connected.delete(this.#report);
      }
    },
  );
  return { connected, resize: () => connected.forEach((report) => report()) };
}

const rows = { total: 1000, rowHeight: 50, overscan: 2 };

afterEach(() => vi.unstubAllGlobals());

describe('virtualScroll', () => {
  it('draws only the overscan before the list is measured', () => {
    expect(virtualScroll(rows).range).toEqual({ start: 0, end: 2 });
  });

  it('follows the scroller while it is watched, and lets go afterwards', () => {
    const resizes = observers();
    const { scroller, list, scrollTo } = page(500);
    const virtual = virtualScroll(rows);

    const stop = virtual.follow(scroller, () => list);
    expect(virtual.range).toEqual({ start: 0, end: 12 });
    scrollTo(5000);
    expect(virtual.range).toEqual({ start: 98, end: 112 });

    stop();
    scrollTo(0);
    expect(virtual.range).toEqual({ start: 98, end: 112 });
    expect(resizes.connected.size).toBe(0);
  });

  it('measures nothing while there is no list', () => {
    observers();
    const { scroller, scrollTo } = page(500);
    const virtual = virtualScroll(rows);

    virtual.follow(scroller, () => undefined);
    scrollTo(5000);

    expect(virtual.range).toEqual({ start: 0, end: 2 });
  });

  it('tells the caller about each resize before it measures, and about each measure', () => {
    const resizes = observers();
    const { scroller, list, scrollTo } = page(500);
    const calls: string[] = [];
    const stop = virtualScroll(rows).follow(scroller, () => list, {
      resized: () => calls.push('resized'),
      measured: () => calls.push('measured'),
    });
    // Once before watching, then as the observer starts.
    expect(calls).toEqual(['resized', 'resized', 'measured']);

    calls.length = 0;
    scrollTo(100);
    resizes.resize();
    expect(calls).toEqual(['measured', 'resized', 'measured']);
    stop();
  });

  it('can be measured by hand, after the caller scrolls', () => {
    const { scroller, list, scrollTo } = page(500);
    const virtual = virtualScroll(rows);
    scrollTo(5000);

    virtual.measure(scroller, list);

    expect(virtual.range).toEqual({ start: 98, end: 112 });
  });
});
