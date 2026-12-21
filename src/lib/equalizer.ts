import type { Equalizer } from './ipc';

/** Centre frequency labels of the six bands, low to high. Must match `BAND_FREQUENCIES` in Rust. */
export const EQUALIZER_BANDS = ['60 Hz', '150 Hz', '400 Hz', '1 kHz', '2.4 kHz', '15 kHz'] as const;

/** Largest boost or cut of one band, in dB. */
export const EQUALIZER_LIMIT_DB = 12;

export const PRESET_CUSTOM = 'Custom';
const PRESET_FLAT = 'Flat';

/** Named presets in the order the dropdown lists them. Must match `PRESETS` in Rust. */
export const EQUALIZER_PRESETS: readonly { name: string; bands: readonly number[] }[] = [
  { name: 'Flat', bands: [0, 0, 0, 0, 0, 0] },
  { name: 'Acoustic', bands: [4, 3, 1, 1, 3, 3] },
  { name: 'Bass Booster', bands: [6, 4.5, 1.5, 0, 0, 0] },
  { name: 'Classical', bands: [3, 2, -1, -1, 2, 3] },
  { name: 'Electronic', bands: [5, 3, -1, 2, 3, 5] },
  { name: 'Hip-Hop', bands: [5, 4, 1, 2, -1, 2] },
  { name: 'Pop', bands: [-1.5, 1.5, 4, 3, 1, -1.5] },
  { name: 'Rock', bands: [5, 3, -2, -1, 3, 5] },
  { name: 'Treble Booster', bands: [0, 0, 0, 2, 5, 6.5] },
  { name: 'Vocal Booster', bands: [-2, -1, 3, 4, 3, 0] },
];

/** The equalizer with a named preset's bands, keeping the on/off switch. */
export function withPreset(current: Equalizer, name: string): Equalizer {
  const preset = EQUALIZER_PRESETS.find((candidate) => candidate.name === name);
  if (!preset) return { ...current, preset: PRESET_CUSTOM, bands: [...current.bands] };
  return { ...current, preset: preset.name, bands: [...preset.bands] };
}

/** The equalizer with one band moved by hand, which makes the preset Custom. */
export function withBand(current: Equalizer, index: number, gain: number): Equalizer {
  // A gain that is not a number is flat; `+ 0` turns -0 into 0.
  const clamped = (Number.isFinite(gain) ? Math.min(EQUALIZER_LIMIT_DB, Math.max(-EQUALIZER_LIMIT_DB, gain)) : 0) + 0;
  const bands = current.bands.map((value, i) => (i === index ? clamped : value));
  return { ...current, preset: PRESET_CUSTOM, bands };
}

/** Flat bands, still switched as the user had it. */
export function reset(current: Equalizer): Equalizer {
  return { ...current, preset: PRESET_FLAT, bands: EQUALIZER_BANDS.map(() => 0) };
}

/** Width and height of the curve's drawing space; the SVG stretches it to the slider area. */
export const CURVE_WIDTH = 600;
export const CURVE_HEIGHT = 100;

/** Where a band's gain sits on the curve: +12 dB at the top, -12 dB at the bottom. */
export function gainToY(gain: number): number {
  return CURVE_HEIGHT / 2 - (gain / EQUALIZER_LIMIT_DB) * (CURVE_HEIGHT / 2);
}

/** The centre of band `index`, matching the slider columns of a six-column grid. */
export function bandX(index: number, count: number = EQUALIZER_BANDS.length): number {
  return ((index + 0.5) / count) * CURVE_WIDTH;
}

/**
 * A smooth line through every band (a Catmull-Rom spline as cubic Beziers), running flat
 * out to both edges. Control points stay inside the drawing space so the line never
 * overshoots the +/-12 dB limits.
 */
export function curvePath(bands: readonly number[]): string {
  if (bands.length === 0) return '';
  const points = [
    { x: 0, y: gainToY(bands[0]) },
    ...bands.map((gain, i) => ({ x: bandX(i, bands.length), y: gainToY(gain) })),
    { x: CURVE_WIDTH, y: gainToY(bands[bands.length - 1]) },
  ];
  const limit = (y: number) => Math.min(CURVE_HEIGHT, Math.max(0, y));
  const round = (n: number) => Math.round(n * 100) / 100;
  let path = `M ${round(points[0].x)} ${round(points[0].y)}`;
  for (let i = 0; i < points.length - 1; i += 1) {
    const before = points[Math.max(0, i - 1)];
    const from = points[i];
    const to = points[i + 1];
    const after = points[Math.min(points.length - 1, i + 2)];
    const c1x = from.x + (to.x - before.x) / 6;
    const c1y = limit(from.y + (to.y - before.y) / 6);
    const c2x = to.x - (after.x - from.x) / 6;
    const c2y = limit(to.y - (after.y - from.y) / 6);
    path += ` C ${round(c1x)} ${round(c1y)} ${round(c2x)} ${round(c2y)} ${round(to.x)} ${round(to.y)}`;
  }
  return path;
}

/** A gain as the label under a slider: `+3 dB`, `-1.5 dB`, `0 dB`. */
export function formatGain(gain: number): string {
  const rounded = Math.round(gain * 10) / 10;
  return `${rounded > 0 ? '+' : ''}${rounded} dB`;
}
