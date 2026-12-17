import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { appStores, fakeBridge, playerState, queueSlice } from '../testing';
import QueuePanel from './QueuePanel.svelte';

const TOTAL_ITEMS = 2_000;

function mountLargeQueue() {
  const bridge = fakeBridge();
  bridge.snapshotState = playerState({ upcoming: TOTAL_ITEMS, queueRevision: 1 });
  bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, TOTAL_ITEMS, 1);

  const { player, queue } = appStores(bridge);
  player.state = bridge.snapshotState;

  const view = render(QueuePanel, {
    props: { player, queue, onclose: () => {} },
  });

  return { bridge, player, queue, view };
}

describe('QueuePanel stress', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('handles live queue mutations mid-drag without sending invalid moveQueueEntry for missing anchors', async () => {
    const rafCallbacks = new Map<number, FrameRequestCallback>();
    let nextRafId = 1;
    const rafSpy = vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => {
      const id = nextRafId++;
      rafCallbacks.set(id, cb);
      return id;
    });
    const cancelSpy = vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation((id) => {
      rafCallbacks.delete(id);
    });

    const { bridge, player, queue, view } = mountLargeQueue();
    const handle = await screen.findByRole('button', { name: 'Move Track 1' });
    const list = view.container.querySelector<HTMLOListElement>('ol.queue-list');
    expect(list).toBeTruthy();
    if (!list) return;

    list.getBoundingClientRect = () => new DOMRect(0, 0, 300, TOTAL_ITEMS * 56);

    // Start dragging row 0 (key = 1).
    await fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientY: 20 });
    expect(rafSpy).toHaveBeenCalled();

    // Simulate live queue mutation mid-drag (track advance + shifted slice).
    const nextState = playerState({ upcoming: TOTAL_ITEMS - 1, queueRevision: 2 });
    bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, TOTAL_ITEMS - 1, 2);
    player.state = nextState;
    await queue.load(0, 15);

    // Drop far outside the loaded slice (position 1500, whose anchor is not loaded).
    await fireEvent.pointerMove(list, { pointerId: 1, clientY: 1500 * 56 + 10 });
    await fireEvent.pointerUp(list, { pointerId: 1, clientY: 1500 * 56 + 10 });

    // Must cancel rAF and NOT send moveQueueEntry for an unloaded anchor.
    expect(cancelSpy).toHaveBeenCalled();
    expect(bridge.commands.filter(([name]) => name === 'moveQueueEntry')).toHaveLength(0);

    view.unmount();
  });

  it('cancels autoScroll animation frame cleanly on Escape during drag', async () => {
    const rafQueue: Array<{ id: number; cb: FrameRequestCallback }> = [];
    let nextRafId = 1;
    vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => {
      const id = nextRafId++;
      rafQueue.push({ id, cb });
      return id;
    });
    const cancelSpy = vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation((id) => {
      const idx = rafQueue.findIndex((entry) => entry.id === id);
      if (idx >= 0) rafQueue.splice(idx, 1);
    });

    const { view } = mountLargeQueue();
    const handle = await screen.findByRole('button', { name: 'Move Track 1' });
    const scroller = view.container.querySelector<HTMLElement>('.queue-scroll');
    const list = view.container.querySelector<HTMLOListElement>('ol.queue-list');
    expect(scroller && list).toBeTruthy();
    if (!scroller || !list) return;

    scroller.getBoundingClientRect = () => new DOMRect(0, 0, 300, 400);
    list.getBoundingClientRect = () => new DOMRect(0, 0, 300, TOTAL_ITEMS * 56);

    // Grab near the bottom edge to trigger autoScroll movement.
    await fireEvent.pointerDown(handle, { button: 0, pointerId: 2, clientY: 390 });
    expect(rafQueue.length).toBe(1);

    // Step a couple of autoScroll frames.
    const first = rafQueue.shift();
    first?.cb(16);
    expect(rafQueue.length).toBe(1);

    // Press Escape mid-autoScroll.
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(cancelSpy).toHaveBeenCalled();
    expect(rafQueue).toHaveLength(0);

    view.unmount();
  });

  it('cancels autoScroll animation frame cleanly on unmount mid-drag', async () => {
    const activeIds = new Set<number>();
    let nextRafId = 1;
    vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation(() => {
      const id = nextRafId++;
      activeIds.add(id);
      return id;
    });
    const cancelSpy = vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation((id) => {
      activeIds.delete(id);
    });

    const { view } = mountLargeQueue();
    const handle = await screen.findByRole('button', { name: 'Move Track 1' });

    await fireEvent.pointerDown(handle, { button: 0, pointerId: 3, clientY: 10 });
    expect(activeIds.size).toBe(1);

    view.unmount();
    expect(cancelSpy).toHaveBeenCalled();
    expect(activeIds.size).toBe(0);
  });
});
