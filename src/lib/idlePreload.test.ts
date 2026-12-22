import { afterEach, describe, expect, it, vi } from 'vitest';
import { preloadWhenIdle } from './idlePreload';
import { deferred } from './testing/deferred';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('preloadWhenIdle', () => {
  it('loads one at a time, each after the window was idle', async () => {
    const idle: (() => void)[] = [];
    vi.stubGlobal('requestAnimationFrame', (frame: () => void) => frame());
    vi.stubGlobal('requestIdleCallback', (run: () => void) => idle.push(run));
    vi.stubGlobal('cancelIdleCallback', () => {});
    const first = deferred<null>();
    const loads = [vi.fn(() => first.promise), vi.fn(async () => {})];

    preloadWhenIdle(loads);
    expect(loads[0]).not.toHaveBeenCalled();
    idle.shift()?.();
    expect(loads[0]).toHaveBeenCalled();
    expect(idle).toHaveLength(0);

    first.resolve(null);
    await vi.waitFor(() => expect(idle).toHaveLength(1));
    expect(loads[1]).not.toHaveBeenCalled();
    idle.shift()?.();
    expect(loads[1]).toHaveBeenCalled();
  });

  it('waits on a timer where idle callbacks are missing, and stops when told', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('requestIdleCallback', undefined);
    const loads = [vi.fn(async () => {}), vi.fn(async () => {})];

    const stop = preloadWhenIdle(loads);
    expect(loads[0]).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(300);
    expect(loads[0]).toHaveBeenCalled();
    stop();
    await vi.advanceTimersByTimeAsync(5000);

    expect(loads[1]).not.toHaveBeenCalled();
  });
});
