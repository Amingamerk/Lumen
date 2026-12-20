import { flushSync } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { lazy } from './lazy.svelte';

const settled = () => new Promise((resolve) => setTimeout(resolve));

describe('lazy', () => {
  it('loads nothing until it is asked for, then loads once and keeps it', async () => {
    const load = vi.fn(async () => ({ default: 'component' }));
    const page = lazy(load);
    expect(load).not.toHaveBeenCalled();

    expect(page.current).toBeUndefined();
    expect(page.current).toBeUndefined();
    await settled();
    flushSync();

    expect(page.current).toBe('component');
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('tries again after a load that failed', async () => {
    const load = vi
      .fn<() => Promise<{ default: string }>>()
      .mockRejectedValueOnce(new Error('no chunk'))
      .mockResolvedValue({ default: 'component' });
    const page = lazy(load);

    expect(page.current).toBeUndefined();
    await settled();
    expect(page.current).toBeUndefined();
    await settled();

    expect(page.current).toBe('component');
  });
});
