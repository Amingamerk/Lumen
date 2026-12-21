import { describe, expect, it } from 'vitest';
import { artUrl, contrastRatio, headerTint, placeholderArt } from './art';

describe('artUrl', () => {
  it.each([64, 300, 800] as const)('names the %d px picture by track id only', (size) => {
    expect(artUrl('a b', size)).toBe(`http://lumen.localhost/art/${size}/a%20b`);
  });
});

describe('placeholderArt', () => {
  it.each([
    ['Night shift', 'NS'],
    ['Antenna', 'A'],
    ['Songs for the long drive home', 'SF'],
    ['søren vale', 'SV'],
    ['  (Live)   at the pier ', 'LA'],
    ['!!!', ''],
  ])('takes initials from %j', (title, initials) => {
    expect(placeholderArt(title).initials).toBe(initials);
  });

  it('gives a title the same cover every time', () => {
    expect(placeholderArt('Low Tide')).toEqual(placeholderArt('Low Tide'));
  });

  it('varies the covers between titles, within the styled range', () => {
    const covers = ['Low Tide', 'Crossings', 'Paper Weather', 'Static Bloom', 'Small Hours'].map(
      placeholderArt,
    );

    for (const { tone, light } of covers) {
      expect([0, 1, 2, 3, 4, 5]).toContain(tone);
      expect([0, 1, 2, 3]).toContain(light);
    }
    expect(new Set(covers.map(({ tone }) => tone)).size).toBeGreaterThan(1);
  });
});

describe('headerTint', () => {
  /** --color-ink in app.css: the light text that sits on a header. */
  const INK = '#f4f2f9';

  function tintOf(color: string) {
    const tint = headerTint(color);
    if (!tint) throw new Error(`no tint for ${color}`);
    return tint;
  }

  it('keeps a colour that light text already reads on', () => {
    expect(headerTint('#2b4a6e')?.glow).toBe('#2b4a6e');
  });

  it.each(['#ffffff', '#ffeb3b', '#7fffd4', '#fa5292'])(
    'darkens %s until light text on it keeps a 4.5:1 contrast',
    (color) => {
      const tint = tintOf(color);
      expect(contrastRatio(INK, tint.glow)).toBeGreaterThanOrEqual(4.5);
      // Darker, not a different colour: the brightest channel stays the brightest.
      const channels = (hex: string) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
      const before = channels(color);
      const after = channels(tint.glow);
      expect(after.indexOf(Math.max(...after))).toBe(before.indexOf(Math.max(...before)));
    },
  );

  it('lays a much darker ground of the same colour under it', () => {
    const tint = tintOf('#3a7bd5');
    expect(contrastRatio(INK, tint.ground)).toBeGreaterThan(contrastRatio(INK, tint.glow));
    expect(contrastRatio(INK, tint.ground)).toBeGreaterThanOrEqual(10);
  });

  it.each(['', 'red', '#fff', '#12345g', 'rgb(1, 2, 3)'])('takes nothing but #rrggbb, not %j', (color) => {
    expect(headerTint(color)).toBeNull();
  });
});
