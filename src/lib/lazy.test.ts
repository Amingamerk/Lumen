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

  it('loads ahead of being asked for, once', async () => {
    const load = vi.fn(async () => ({ default: 'component' }));
    const page = lazy(load);

    await page.preload();
    await page.preload();

    expect(page.current).toBe('component');
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('loads again when asked for after a preload that failed', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const load = vi
      .fn<() => Promise<{ default: string }>>()
      .mockRejectedValueOnce(new Error('no chunk'))
      .mockResolvedValue({ default: 'component' });
    const page = lazy(load);

    await page.preload();
    expect(load).toHaveBeenCalledTimes(1);
    expect(page.current).toBeUndefined();
    await settled();

    expect(page.current).toBe('component');
    logged.mockRestore();
  });

  it('tries again at once when it was asked for while the failing preload ran', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const load = vi
      .fn<() => Promise<{ default: string }>>()
      .mockRejectedValueOnce(new Error('no chunk'))
      .mockResolvedValue({ default: 'component' });
    const page = lazy(load);

    const preloading = page.preload();
    expect(page.current).toBeUndefined();
    await preloading;
    await settled();

    expect(page.current).toBe('component');
    logged.mockRestore();
  });

  it('logs a load that failed and tries again', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const failure = new Error('no chunk');
    const load = vi
      .fn<() => Promise<{ default: string }>>()
      .mockRejectedValueOnce(failure)
      .mockResolvedValue({ default: 'component' });
    const page = lazy(load);

    expect(page.current).toBeUndefined();
    await settled();
    expect(page.current).toBeUndefined();
    await settled();

    expect(page.current).toBe('component');
    expect(logged).toHaveBeenCalledExactlyOnceWith(expect.any(String), failure);
    logged.mockRestore();
  });

  it('does not retry a later preload at once for an earlier click', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const load = vi.fn<() => Promise<{ default: string }>>().mockRejectedValue(new Error('gone'));
    const page = lazy(load);
    expect(page.current).toBeUndefined();
    await settled();

    await page.preload();
    await settled();

    expect(load).toHaveBeenCalledTimes(2);
    logged.mockRestore();
  });

  it('does not loop on a load that keeps failing', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const load = vi.fn<() => Promise<{ default: string }>>().mockRejectedValue(new Error('gone'));
    const page = lazy(load);

    const preloading = page.preload();
    expect(page.current).toBeUndefined();
    await preloading;
    await settled();
    await settled();

    expect(load).toHaveBeenCalledTimes(2);
    logged.mockRestore();
  });
});
