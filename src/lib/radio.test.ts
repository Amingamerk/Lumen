import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('svelte', () => ({
  getContext: vi.fn(),
  setContext: vi.fn(),
}));

import { getContext, setContext } from 'svelte';
import { provideRadio, useRadio } from './radio';

const mockedGetContext = vi.mocked(getContext);
const mockedSetContext = vi.mocked(setContext);

beforeEach(() => {
  mockedGetContext.mockReturnValue(undefined);
  mockedSetContext.mockClear();
});

describe('useRadio', () => {
  it('returns undefined where nothing provides it', () => {
    expect(useRadio()).toBeUndefined();
    expect(mockedGetContext).toHaveBeenCalled();
  });

  it('returns the start handler a parent provided', () => {
    const start = vi.fn();
    mockedGetContext.mockReturnValue(start);

    const radio = useRadio();

    expect(radio).toBe(start);
    radio?.('track-1');
    expect(start).toHaveBeenCalledWith('track-1');
  });
});

describe('provideRadio', () => {
  it('hands the start handler down to descendants', () => {
    const start = vi.fn();

    provideRadio(start);

    expect(mockedSetContext).toHaveBeenCalledTimes(1);
    expect(mockedSetContext).toHaveBeenCalledWith(expect.anything(), start);
  });
});
