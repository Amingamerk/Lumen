// How long a notice with something to press stays, and what it may stand over.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { PlayerStore } from './player.svelte';

const undo = () => ({ label: 'Undo', run: vi.fn() });
const store = () => new PlayerStore(fakeBridge());

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('a notice with an action', () => {
  it('goes by itself, later than a plain confirmation', () => {
    const player = store();
    player.offer('Removed', undo());

    vi.advanceTimersByTime(4000);
    expect(player.notice?.message).toBe('Removed');
    vi.advanceTimersByTime(4000);
    expect(player.notice).toBeNull();
  });

  it('stays while it is held, and goes a while after it is let go', () => {
    const player = store();
    player.offer('Removed', undo());
    player.hold(true);

    vi.advanceTimersByTime(60_000);
    player.say('Added to the queue');
    expect(player.notice?.message).toBe('Removed');
    player.hold(false);
    vi.advanceTimersByTime(8000);
    expect(player.notice).toBeNull();
  });

  it('gives way to a newer one while held', () => {
    const player = store();
    player.offer('First', undo());
    player.hold(true);

    player.offer('Second', undo());

    expect(player.notice?.message).toBe('Second');
    vi.advanceTimersByTime(8000);
    expect(player.notice).toBeNull();
  });

  it('runs its action once', () => {
    const player = store();
    const action = undo();
    player.offer('Removed', action);

    player.act();
    player.act();

    expect(action.run).toHaveBeenCalledTimes(1);
    expect(player.notice).toBeNull();
  });

  it('hands the screen back to the failure it stood over', () => {
    const player = store();
    player.warn('The backup failed');

    player.offer('Removed', undo());
    player.offer('Removed again', undo());
    player.dismissNotice();

    expect(player.notice?.message).toBe('The backup failed');
  });

  it('brings back nothing that was not under it', () => {
    const player = store();
    player.warn('The backup failed');
    player.offer('Removed', undo());
    player.dismissNotice();
    player.dismissNotice();

    player.offer('Removed again', undo());
    vi.advanceTimersByTime(8000);

    expect(player.notice).toBeNull();
  });
});
