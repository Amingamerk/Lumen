import { describe, expect, it } from 'vitest';
import app from '../../App.svelte?raw';
import helper from './app.ts?raw';

/** The files named in `code` by `pattern`, without the way there. */
const files = (code: string, pattern: RegExp) =>
  [...code.matchAll(pattern)].map(([, path]) => path.replace(/^.*\/(?=[^/]+$)/, '')).sort();

describe('the app for tests', () => {
  it('imports every page the app loads when asked for', () => {
    const lazy = files(app, /import\('([^']+\.svelte)'\)/g);
    expect(lazy.length).toBeGreaterThan(0);
    expect(files(helper, /^import '([^']+\.svelte)';$/gm)).toEqual(lazy);
  });
});
