import { describe, expect, it } from 'vitest';
import {
  countLabel,
  formatClock,
  greeting,
  formatDateTime,
  formatDuration,
  formatNumber,
  formatTotalDuration,
  hitLine,
} from './format';

describe('formatDuration', () => {
  it.each([
    [0, '0:00'],
    [9_000, '0:09'],
    [201_000, '3:21'],
    [201_999, '3:21'],
    [600_000, '10:00'],
    [3_723_000, '1:02:03'],
  ])('shows %i ms as %s', (ms, shown) => {
    expect(formatDuration(ms)).toBe(shown);
  });
});

describe('formatTotalDuration', () => {
  it.each([
    [201_000, '3 min'],
    [3_599_000, '1 hr'],
    [3_600_000, '1 hr'],
    [3_720_000, '1 hr 2 min'],
    [1_005_000_000, '279 hr 10 min'],
    [4_320_000_000, '1,200 hr'],
    [20_000, '1 min'],
  ])('shows %i ms as %s, never breaking a number from its unit', (ms, shown) => {
    expect(formatTotalDuration(ms).replaceAll(' ', '_')).toBe(
      shown.replace(/(\d) /g, '$1_'),
    );
  });
});

describe('formatNumber', () => {
  it('groups thousands', () => {
    expect(formatNumber(5000)).toBe('5,000');
  });
});

describe('countLabel', () => {
  it('uses the singular for exactly one', () => {
    expect(countLabel(1, 'track', 'tracks')).toBe('1 track');
    expect(countLabel(0, 'track', 'tracks')).toBe('0 tracks');
    expect(countLabel(2, 'track', 'tracks')).toBe('2 tracks');
  });
});

describe('hitLine', () => {
  it.each([
    [{ kind: 'album', by: ['Ada Brook'], detail: '2021' }, 'Album · Ada Brook · 2021'],
    [{ kind: 'album', by: ['Ada Brook', 'Mira Sol'], detail: null }, 'Album · Ada Brook, Mira Sol'],
    [{ kind: 'artist', by: [], detail: '1.2M subscribers' }, 'Artist · 1.2M subscribers'],
    [{ kind: 'playlist', by: [], detail: null }, 'Playlist'],
  ] as const)('writes %j as %s', (hit, line) => {
    expect(hitLine({ ...hit, by: [...hit.by] })).toBe(line);
  });
});

describe('formatClock and formatDateTime', () => {
  const ms = new Date(2026, 10, 30, 14, 5).getTime();
  const time = { hour: '2-digit', minute: '2-digit' } as const;
  const date = { dateStyle: 'medium', timeStyle: 'short' } as const;

  // English, Danish, Arabic and Japanese. `undefined` is the system's own.
  it.each([undefined, 'en-US', 'en-GB', 'da-DK', 'ar-EG', 'ja-JP'])(
    'writes a time as %s does',
    (locale) => {
      expect(formatClock(ms, locale)).toBe(new Intl.DateTimeFormat(locale, time).format(ms));
      expect(formatDateTime(ms, locale)).toBe(new Intl.DateTimeFormat(locale, date).format(ms));
    },
  );
});

describe('greeting', () => {
  it.each([
    [4, 'Good evening'],
    [5, 'Good morning'],
    [11, 'Good morning'],
    [12, 'Good afternoon'],
    [17, 'Good afternoon'],
    [18, 'Good evening'],
  ])('greets at %i:00 with %s', (hour, words) => {
    expect(greeting(new Date(2026, 0, 1, hour))).toBe(words);
  });
});
