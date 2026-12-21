// Covers. Rust serves real thumbnails at `lumen://art/<size>/<track id>`; the
// placeholders drawn here are what shows until one arrives, or when there is none.

/**
 * The sizes Rust makes, in pixels on a side. 800 is the big picture of Now
 * Playing: Rust fetches it only when asked, so lists and cards use 64 and 300.
 */
export type ArtSize = 64 | 300 | 800;

/**
 * Where a track's picture is. On Windows, WebView2 reaches a `lumen://` handler
 * as `http://lumen.localhost/`. The address holds a track id and nothing else:
 * where the picture lives stays in Rust.
 */
export function artUrl(trackId: string, size: ArtSize): string {
  return `http://lumen.localhost/art/${size}/${encodeURIComponent(trackId)}`;
}

/** How many tones and light positions app.css styles. */
const TONES = 6;
const LIGHTS = 4;

/** The same title always gets the same cover. */
export function placeholderArt(title: string): { initials: string; tone: number; light: number } {
  const initials = title
    .split(/\s+/)
    .flatMap((word) => word.match(/[\p{L}\p{N}]/u)?.[0] ?? [])
    .slice(0, 2)
    .join('')
    .toUpperCase();

  const bits = hash(title);
  return { initials, tone: (bits >>> 8) % TONES, light: (bits >>> 20) % LIGHTS };
}

/** FNV-1a with a final mix, so that similar titles still land far apart. */
function hash(text: string): number {
  let value = 0x811c9dc5;
  for (const char of text) {
    value = Math.imul(value ^ (char.codePointAt(0) ?? 0), 0x01000193);
  }
  value = Math.imul(value ^ (value >>> 16), 0x85ebca6b);
  value = Math.imul(value ^ (value >>> 13), 0xc2b2ae35);
  return (value ^ (value >>> 16)) >>> 0;
}

/** --color-ink in app.css: the light text a header carries. */
const INK = '#f4f2f9';
/** WCAG AA for body text. */
const READABLE = 4.5;
/** How bright the ground under a header is, next to its glow. */
const GROUND = 0.3;

/**
 * The colours a tinted header is drawn with, from the dominant colour Rust took
 * from its cover: a glow that light text still reads on (the colour, darkened if
 * it is too bright), and a much darker ground of the same colour. Anything but
 * `#rrggbb` gives `null`, and the placeholder tone stays.
 */
export function headerTint(color: string): { glow: string; ground: string } | null {
  const channels = parse(color);
  if (!channels) return null;
  let glow = channels;
  // Each step keeps the colour and takes a little light away.
  while (contrastRatio(INK, hex(glow)) < READABLE) {
    glow = glow.map((channel) => Math.floor(channel * 0.95));
  }
  return { glow: hex(glow), ground: hex(glow.map((channel) => Math.round(channel * GROUND))) };
}

/** The WCAG contrast ratio of two `#rrggbb` colours, from 1 to 21. */
export function contrastRatio(a: string, b: string): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

function parse(color: string): number[] | null {
  if (!/^#[0-9a-f]{6}$/i.test(color)) return null;
  return [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16));
}

function hex(channels: number[]): string {
  return `#${channels.map((channel) => channel.toString(16).padStart(2, '0')).join('')}`;
}

function luminance(color: string): number {
  const [r, g, b] = (parse(color) ?? [0, 0, 0]).map((channel) => {
    const value = channel / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
