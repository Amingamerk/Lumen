import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { readAppCss } from './lib/testing/css';

const css = readAppCss();

function collectFiles(dir: string, ext: string): string[] {
  const results: string[] = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    const info = statSync(full);
    if (info.isDirectory()) results.push(...collectFiles(full, ext));
    else if (full.endsWith(ext)) results.push(full);
  }
  return results;
}

function colorToken(name: string): string {
  const value = css.match(new RegExp(`--color-${name}:\\s*(#[0-9a-f]{6});`))?.[1];
  if (!value) throw new Error(`missing --color-${name}`);
  return value;
}

function hexToRgb(hex: string): readonly [number, number, number] {
  return [
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  ] as const;
}

function luminance([r, g, b]: readonly [number, number, number]): number {
  const [lr, lg, lb] = [r, g, b].map((c) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
}

function contrast(fg: string, bg: string): number {
  const [low, high] = [luminance(hexToRgb(colorToken(fg))), luminance(hexToRgb(colorToken(bg)))].sort(
    (a, b) => a - b,
  );
  return (high + 0.05) / (low + 0.05);
}

describe('styles contract', () => {
  it('orders the entire z-index token ladder strictly', () => {
    const order = ['sticky', 'resizer', 'drawer', 'modal', 'toast', 'skip', 'popover'] as const;
    const values = order.map((name) => {
      const match = css.match(new RegExp(`--z-${name}:\\s*(\\d+);`));
      expect(match, `missing --z-${name}`).toBeTruthy();
      return Number(match?.[1]);
    });

    for (let i = 1; i < values.length; i += 1) {
      expect(values[i], `--z-${order[i]} must exceed --z-${order[i - 1]}`).toBeGreaterThan(
        values[i - 1],
      );
    }
  });

  it('has zero rogue z-50 or unguarded transition-* utility classes in any .svelte file', () => {
    const svelteFiles = collectFiles('src', '.svelte');
    expect(svelteFiles.length).toBeGreaterThan(0);

    const rogueZ = /\bz-50\b/;
    const unguardedTransition = /(?<!motion-safe:)\btransition-(?:all|colors|opacity|shadow|transform)\b/;

    for (const file of svelteFiles) {
      const content = readFileSync(file, 'utf8');
      expect(content, `${file} contains rogue z-50`).not.toMatch(rogueZ);
      expect(content, `${file} contains unguarded transition-* utility`).not.toMatch(
        unguardedTransition,
      );
    }
  });

  it('meets WCAG AA (>= 4.5:1) for all text tokens across every surface including interactive rows', () => {
    const surfaces = ['night', 'deck', 'raise', 'lit'];
    const textTokens = ['ink', 'ink-soft', 'ink-faint', 'lume-hi', 'youtube', 'soundcloud', 'spotify'];

    for (const surface of surfaces) {
      for (const fg of textTokens) {
        expect(contrast(fg, surface), `${fg} on ${surface}`).toBeGreaterThanOrEqual(4.5);
      }
    }

    // Ensure dark ink on accent surfaces also meets WCAG AA.
    for (const accent of ['lume', 'lume-hi']) {
      expect(contrast('night', accent), `night on ${accent}`).toBeGreaterThanOrEqual(4.5);
    }
  });
});
