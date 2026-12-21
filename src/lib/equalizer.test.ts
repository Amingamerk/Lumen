import { describe, expect, it } from 'vitest';
import {
  EQUALIZER_PRESETS,
  curvePath,
  formatGain,
  gainToY,
  reset,
  withBand,
  withPreset,
} from './equalizer';
import type { Equalizer } from './ipc';

const base: Equalizer = { enabled: true, preset: 'Rock', bands: [5, 3, -2, -1, 3, 5] };

describe('equalizer helpers', () => {
  it('lists the ten named presets in dropdown order, all within +/-12 dB', () => {
    expect(EQUALIZER_PRESETS.map((p) => p.name)).toEqual([
      'Flat',
      'Acoustic',
      'Bass Booster',
      'Classical',
      'Electronic',
      'Hip-Hop',
      'Pop',
      'Rock',
      'Treble Booster',
      'Vocal Booster',
    ]);
    for (const preset of EQUALIZER_PRESETS) {
      expect(preset.bands).toHaveLength(6);
      expect(preset.bands.every((g) => Math.abs(g) <= 12)).toBe(true);
    }
  });

  it('applies a preset, keeps the switch, and treats unknown names as Custom', () => {
    expect(withPreset({ ...base, enabled: false }, 'Pop')).toEqual({
      enabled: false,
      preset: 'Pop',
      bands: [-1.5, 1.5, 4, 3, 1, -1.5],
    });
    expect(withPreset(base, 'Custom')).toEqual({ ...base, preset: 'Custom' });
  });

  it('moves one band, makes the preset Custom and clamps to the limit', () => {
    expect(withBand(base, 2, 4).bands).toEqual([5, 3, 4, -1, 3, 5]);
    expect(withBand(base, 2, 4).preset).toBe('Custom');
    expect(withBand(base, 0, 99).bands[0]).toBe(12);
    expect(withBand(base, 0, -99).bands[0]).toBe(-12);
  });

  it('holds a band that is not a number flat and never stores -0', () => {
    expect(withBand(base, 1, Number.NaN).bands[1]).toBe(0);
    expect(withBand(base, 1, Number.POSITIVE_INFINITY).bands[1]).toBe(0);
    expect(Object.is(withBand(base, 1, -0).bands[1], 0)).toBe(true);
  });

  it('resets to Flat and keeps the switch', () => {
    expect(reset(base)).toEqual({ enabled: true, preset: 'Flat', bands: [0, 0, 0, 0, 0, 0] });
  });

  it('draws +12 dB at the top and -12 dB at the bottom', () => {
    expect(gainToY(12)).toBe(0);
    expect(gainToY(0)).toBe(50);
    expect(gainToY(-12)).toBe(100);
  });

  it('draws a smooth path through every band that never leaves the drawing space', () => {
    const path = curvePath([12, -12, 12, -12, 12, -12]);
    expect(path.startsWith('M 0 0')).toBe(true);
    expect(path.match(/C/g)).toHaveLength(7);
    const numbers = path.replace(/[MC]/g, '').trim().split(/\s+/).map(Number);
    const ys = numbers.filter((_, i) => i % 2 === 1);
    expect(Math.min(...ys)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...ys)).toBeLessThanOrEqual(100);
    expect(curvePath([])).toBe('');
  });

  it('formats gains with a sign', () => {
    expect(formatGain(3)).toBe('+3 dB');
    expect(formatGain(-1.5)).toBe('-1.5 dB');
    expect(formatGain(0)).toBe('0 dB');
  });
});
