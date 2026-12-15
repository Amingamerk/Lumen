// Made-up songs for the UI preview. Every name is invented; no row has a picture,
// so nothing is asked of the art protocol and the placeholder covers show.
import type { LibraryArtist, SourceKind, SourceTag, TrackRow } from '../lib/ipc';

const FIRST = ['Paper', 'Velvet', 'Quiet', 'Neon', 'Salt', 'Glass', 'Hollow', 'Golden', 'Silver', 'Late'];
const SECOND = ['Harbor', 'Engines', 'Gardens', 'Signals', 'Rivers', 'Lanterns', 'Orbits', 'Streets'];
const ARTISTS = [
  'Mira Sol',
  'Juno Park',
  'The Low Hours',
  'Ada Vance',
  'Kestrel Bay',
  'North of Nowhere',
  'Oslo Dreamers',
  'Tamsin Grey',
];
const ALBUMS = ['Low Tide', 'Open Water', 'Night Bus', null, 'Small Rooms', 'Static Bloom'];

const TAGS: Record<SourceKind, SourceTag> = {
  youtube: { source: 'youtube', badge: 'YT' },
  soundcloud: { source: 'soundcloud', badge: 'SC' },
  spotify: { source: 'spotify', badge: 'SP' },
};

/** The sources a row is found on, so every badge mix shows up. */
function sourcesOf(n: number): SourceTag[] {
  switch (n % 5) {
    case 0:
      return [TAGS.youtube];
    case 1:
      return [TAGS.spotify, TAGS.youtube];
    case 2:
      return [TAGS.soundcloud];
    case 3:
      return [TAGS.youtube, TAGS.soundcloud];
    default:
      return [TAGS.spotify];
  }
}

/** The `n`-th made-up song; the same `n` always gives the same row. */
export function sampleTrack(n: number, prefix = 's'): TrackRow {
  const title = `${FIRST[n % FIRST.length]} ${SECOND[(n + Math.floor(n / FIRST.length)) % SECOND.length]}`;
  const artists = [ARTISTS[n % ARTISTS.length]];
  if (n % 7 === 3) artists.push(ARTISTS[(n + 3) % ARTISTS.length]);
  const row: TrackRow = {
    id: `${prefix}${n}`,
    title: n >= FIRST.length * SECOND.length ? `${title} ${Math.floor(n / 80) + 1}` : title,
    artists,
    album: ALBUMS[n % ALBUMS.length],
    durationMs: 150_000 + ((n * 37_000) % 150_000),
    hasArt: false,
    sources: sourcesOf(n),
    addedAt: Date.UTC(2026, 10, 1) + n * 3_600_000,
  };
  // A few rows show the states the UI has to draw.
  if (n % 23 === 4) row.unmatched = true;
  if (n % 31 === 9) row.unplayable = 'blocked';
  return row;
}

export function sampleTracks(count: number, from = 0, prefix = 's'): TrackRow[] {
  return Array.from({ length: count }, (_, at) => sampleTrack(from + at, prefix));
}

/** The artists of `songs`, as the library lists them. */
export function artistsOf(songs: TrackRow[]): LibraryArtist[] {
  const byName = new Map<string, LibraryArtist>();
  for (const row of songs) {
    for (const name of row.artists) {
      const artist = byName.get(name) ?? { name, trackCount: 0, coverTrack: null, sources: [] };
      artist.trackCount += 1;
      for (const tag of row.sources) {
        if (!artist.sources.includes(tag.source)) artist.sources.push(tag.source);
      }
      byName.set(name, artist);
    }
  }
  return [...byName.values()].sort((a, b) => a.name.localeCompare(b.name));
}
