import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { restoreScroll } from './restoreScroll';

const observe = vi.fn();
const disconnect = vi.fn();
let grow = () => {};

/** A scroller whose content is too short, so the restoring goes on waiting. */
function start() {
  const scroller = document.createElement('div');
  const set = vi.fn();
  Object.defineProperty(scroller, 'scrollTop', { get: () => 0, set });
  const content = document.createElement('div');
  const done = vi.fn();
  restoreScroll(scroller, content, 600, done);
  return { content, done, set };
}

describe('restoreScroll', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(callback: () => void) {
          grow = callback;
        }
        observe = observe;
        disconnect = disconnect;
      },
    );
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
  });

  it('gives up after three seconds', async () => {
    const { content, done, set } = start();
    expect(observe).toHaveBeenCalledWith(content);

    await vi.advanceTimersByTimeAsync(2999);
    expect(done).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);

    expect(disconnect).toHaveBeenCalledOnce();
    expect(done).toHaveBeenCalledOnce();
    set.mockClear();
    grow();
    expect(set).not.toHaveBeenCalled();
  });

  it.each(['pointerdown', 'keydown'])('stops on %s', async (type) => {
    const { done } = start();
    const removed = vi.spyOn(window, 'removeEventListener');

    window.dispatchEvent(new Event(type));

    expect(disconnect).toHaveBeenCalledOnce();
    expect(done).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
    expect(removed.mock.calls.map(([name]) => name)).toEqual(['wheel', 'pointerdown', 'keydown']);
    removed.mockRestore();
  });
});
