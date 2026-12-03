import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('svelte', () => ({
  getContext: vi.fn(),
  setContext: vi.fn(),
}));

import { getContext, setContext } from 'svelte';
import { providePlayback, usePlayback } from './playback';

const mockedGetContext = vi.mocked(getContext);
const mockedSetContext = vi.mocked(setContext);

beforeEach(() => {
  mockedGetContext.mockReturnValue(undefined);
  mockedSetContext.mockClear();
});

describe('usePlayback', () => {
  it('is not connected where nothing provides it', () => {
    const playback = usePlayback();

    expect(playback()).toBe(false);
    expect(mockedGetContext).toHaveBeenCalled();
  });

  it('creates a fresh fallback check on every call', () => {
    expect(usePlayback()).not.toBe(usePlayback());
  });

  it('returns the connected check a parent provided', () => {
    const connected = () => true;
    mockedGetContext.mockReturnValue(connected);

    const playback = usePlayback();

    expect(playback).toBe(connected);
    expect(playback()).toBe(true);
  });

  it('reports disconnected when the provided check says so', () => {
    mockedGetContext.mockReturnValue(() => false);

    expect(usePlayback()()).toBe(false);
  });
});

describe('providePlayback', () => {
  it('hands the connected check down to descendants', () => {
    const connected = () => true;

    providePlayback(connected);

    expect(mockedSetContext).toHaveBeenCalledTimes(1);
    expect(mockedSetContext).toHaveBeenCalledWith(expect.anything(), connected);
  });
});
