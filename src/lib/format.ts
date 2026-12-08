import type { Unplayable } from './ipc';

/** What a row says about a song that cannot be played. */
export const UNPLAYABLE: Record<Unplayable, string> = {
  preview: 'Preview only',
  blocked: 'Not available here',
  refused: 'Cannot be played',
  gone: 'No longer on SoundCloud',
};

/** What Home says instead of naming itself, by the time of day. */
export function greeting(now: Date): string {
  const hour = now.getHours();
  if (hour >= 5 && hour < 12) return 'Good morning';
  return hour >= 12 && hour < 18 ? 'Good afternoon' : 'Good evening';
}

/** A time of day, as the system writes it. */
export function formatClock(ms: number, locale?: string): string {
  return new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }).format(ms);
}

// English, as the words around the dates are.
const dates = new Intl.DateTimeFormat('en', { dateStyle: 'medium' });

/** A day, as `Oct 14, 2026`. */
export function formatDate(ms: number): string {
  return dates.format(ms);
}

/** A date and time of day, as the system writes them. */
export function formatDateTime(ms: number, locale?: string): string {
  return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(ms);
}

/** A track length as `3:21`, or `1:02:03` from an hour up. */
export function formatDuration(ms: number): string {
  const total = Math.floor(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = String(total % 60).padStart(2, '0');
  return hours
    ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}`
    : `${minutes}:${seconds}`;
}

// English, as the words around the numbers are.
const numbers = new Intl.NumberFormat('en');

export function formatNumber(value: number): string {
  return numbers.format(value);
}

/** The length of a whole list as `45 min` or `279 hr 10 min`, to the minute. */
export function formatTotalDuration(ms: number): string {
  const total = Math.max(1, Math.round(ms / 60_000));
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  // A number never wraps away from its unit.
  return [
    hours ? `${formatNumber(hours)}\u00a0hr` : '',
    minutes ? `${minutes}\u00a0min` : '',
  ]
    .filter(Boolean)
    .join(' ');
}

export function countLabel(count: number, one: string, many: string): string {
  return `${numbers.format(count)} ${count === 1 ? one : many}`;
}

const HIT_LABELS = { song: 'Song', album: 'Album', artist: 'Artist', playlist: 'Playlist' } as const;

/** What a search hit is called in a row: its type. */
export function hitLabel(kind: keyof typeof HIT_LABELS): string {
  return HIT_LABELS[kind];
}

/** A hit's one line under its title: `Album · Ada Brook · 2021`. */
export function hitLine(hit: { kind: keyof typeof HIT_LABELS; by: string[]; detail: string | null }): string {
  const by = hit.by.join(', ');
  return [hitLabel(hit.kind), by, hit.detail].filter(Boolean).join(' · ');
}
