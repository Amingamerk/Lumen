// The rows of the library panel, and how they are filtered and sorted.
import { countLabel } from './format';
import type { LibraryArtist, PlaylistSummary, SourceKind } from './ipc';
import { SOURCE_NAMES } from './sources';
import type { LibraryPart } from './stores/library.svelte';

export type ItemKind = 'playlists' | 'artists' | 'liked';

export type LibrarySort = 'added' | 'newest' | 'name' | 'songs';

export const SORT_NAMES: Record<LibrarySort, string> = {
  added: 'Date added',
  newest: 'Newest first',
  name: 'A to Z',
  songs: 'Most songs',
};

interface Row {
  key: string;
  name: string;
  count: number;
  sources: SourceKind[];
}

export type LibraryItem =
  | (Row & { kind: 'playlists'; id: string; cover: string | null; from: SourceKind | null })
  | (Row & { kind: 'artists'; cover: string | null })
  | (Row & { kind: 'liked'; part: LibraryPart; from: SourceKind | null });

/** How many songs each list of liked songs holds. */
export interface LikedCounts {
  lumen: number;
  spotify: number;
  soundcloud: number;
  youtube: number;
}

/**
 * A row of one kind. Pages that draw one kind at a time can take one of
 * these and read the fields of that kind straight off.
 */
export type PlaylistItem = LibraryItem & { kind: 'playlists' };
export type ArtistItem = LibraryItem & { kind: 'artists' };
export type LikedItem = LibraryItem & { kind: 'liked' };

/** The lists of liked songs that hold something. */
export function likedItems(counts: LikedCounts): LikedItem[] {
  const lists = [
    { name: 'Liked songs', part: 'liked', from: null, count: counts.lumen },
    { name: 'Spotify liked songs', part: 'spotify', from: 'spotify', count: counts.spotify },
    { name: 'SoundCloud likes', part: 'soundcloud', from: 'soundcloud', count: counts.soundcloud },
    { name: 'YouTube Music likes', part: 'youtube', from: 'youtube', count: counts.youtube },
  ] as const;
  return lists
    .filter((list) => list.count > 0)
    .map((list) => ({
      ...list,
      kind: 'liked',
      key: `liked/${list.part}`,
      sources: list.from ? [list.from] : [],
    }));
}

export function playlistItems(playlists: PlaylistSummary[]): PlaylistItem[] {
  return playlists.map((playlist) => ({
    kind: 'playlists',
    key: playlist.id,
    id: playlist.id,
    name: playlist.name,
    count: playlist.trackCount,
    cover: playlist.coverTrack,
    from: playlist.importedFrom,
    sources: playlist.importedFrom ? [playlist.importedFrom] : [],
  }));
}

export function artistItems(artists: LibraryArtist[]): ArtistItem[] {
  return artists.map((artist) => ({
    kind: 'artists',
    key: `artist/${artist.name}`,
    name: artist.name,
    count: artist.trackCount,
    cover: artist.coverTrack,
    sources: artist.sources,
  }));
}

/** The muted line under a name. */
export function itemLine(item: LibraryItem): string {
  const songs = countLabel(item.count, 'song', 'songs');
  if (item.kind === 'artists') return `Artist · ${songs}`;
  if (item.kind === 'liked') return `Liked songs · ${songs}`;
  return `Playlist · ${item.from ? SOURCE_NAMES[item.from] : songs}`;
}

/** What a screen reader is told a row is. */
export function itemLabel(item: LibraryItem): string {
  if (item.kind === 'artists') return `${item.name}, artist`;
  if (item.kind === 'liked') return `${item.name}, ${countLabel(item.count, 'song', 'songs')}`;
  return `${item.name}, playlist${item.from ? ` from ${SOURCE_NAMES[item.from]}` : ''}`;
}

const byName = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });

/** `items` in the order asked for, given as Rust lists them: the oldest first. */
export function sortItems<T extends LibraryItem>(items: T[], sort: LibrarySort): T[] {
  if (sort === 'added') return items;
  if (sort === 'newest') return [...items].reverse();
  if (sort === 'name') return [...items].sort((a, b) => byName.compare(a.name, b.name));
  return [...items].sort((a, b) => b.count - a.count);
}
