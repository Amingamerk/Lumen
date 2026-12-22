import { cleanup, render } from '@testing-library/svelte';
import type { Component } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import HeartIcon from './HeartIcon.svelte';
import { pickWeight } from './pickWeight';
import PlayIcon from './PlayIcon.svelte';

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

const paths = (Icon: Component, weight?: string) =>
  [...render(Icon, { weight }).container.querySelectorAll('svg path')].map((path) => path.getAttribute('d'));

describe('icons', () => {
  it('draw a different shape for each shipped weight', () => {
    const regular = paths(HeartIcon as Component, 'regular');
    const fill = paths(HeartIcon as Component, 'fill');
    expect(regular).not.toEqual([]);
    expect(fill).not.toEqual([]);
    expect(fill).not.toEqual(regular);
    expect(paths(HeartIcon as Component)).toEqual(regular);
  });

  it('fail loudly in dev and tests for a weight they do not ship', () => {
    expect(() => paths(PlayIcon as Component, 'thin')).toThrow('PlayIcon does not ship the "thin" weight');
  });

  it('draw the first shipped weight rather than nothing in a release build', () => {
    vi.stubEnv('DEV', false);
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(pickWeight('PlayIcon', ['regular', 'fill'], 'thin')).toBe('regular');
    expect(error).toHaveBeenCalledOnce();
  });
});
