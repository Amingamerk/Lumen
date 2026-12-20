import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { PlaylistSummary, SourceKind, TrackRow } from './types';

/** One compact tile at the top of Home. */
export type QuickPick =
  | { kind: 'playlist'; playlist: PlaylistSummary }
  | { kind: 'song'; track: TrackRow };

/** The shelves on Home, each bounded. A shelf with nothing is empty. */
export interface HomeView {
  /** The source these shelves are filtered by, or `null` for all of them. */
  source: SourceKind | null;
  /** Playlists played lately, then songs played lately: eight at most. */
  quick: QuickPick[];
  /** Songs played, the latest first, each once. */
  recent: TrackRow[];
  /** Liked songs, the newest like first. */
  liked: TrackRow[];
  playlists: PlaylistSummary[];
}

/** Home's recommendation rows. A row with nothing to show is empty, or `null`. */
export interface HomeRecs {
  /** Songs from the radio of a song played lately, named by `seed`, its title. */
  because: { seed: string; tracks: TrackRow[] } | null;
  /** Songs by artists the user likes or finishes often. */
  more: TrackRow[];
  /** Liked or often-played songs not played for a month. */
  rediscover: TrackRow[];
}

/** The Discover page's sections. A section with nothing to show is empty. */
export interface DiscoverView {
  /** The source these sections are filtered by, or `null` for all of them. */
  source: SourceKind | null;
  /** Songs played lately, the latest first: each can seed a radio. */
  recentSeeds: TrackRow[];
  /** At most two rows of songs from the radios of songs played lately. */
  because: { seed: string; tracks: TrackRow[] }[];
  /** Picks from what the user likes. */
  forYou: TrackRow[];
  /** The playlists that fit the user best. */
  playlists: PlaylistSummary[];
  /** Liked or often-played songs not played for a month. */
  rediscover: TrackRow[];
}

export type SourceFilter = 'all' | 'youtube' | 'soundcloud' | 'spotify';

/** The type chip: which kind of result a live search asks for. */
export type SearchKind = 'all' | 'songs' | 'albums' | 'artists' | 'playlists';

export type HitKind = 'song' | 'album' | 'artist' | 'playlist';

/** An album, artist or playlist a search found. Its picture is at `artUrl(id, size)`. */
export interface HitRow {
  id: string;
  kind: HitKind;
  title: string;
  /** The artists of an album or song, or the author of a playlist. */
  by: string[];
  /** What else the service said, such as an album's year or a playlist's size. */
  detail: string | null;
  hasArt: boolean;
  /** Whether a page of its songs can be opened. A hit that cannot is not pressable. */
  openable: boolean;
}

/** Where an opened page stands. */
export type HitPageStatus = 'loading' | 'ready' | 'empty' | 'offline' | 'unexpected' | 'blocked';

/** The page of an album, artist or playlist that a search hit opened. */
export interface HitPage {
  hit: HitRow;
  status: HitPageStatus;
  tracks: TrackRow[];
}

/** The best match with the songs that play from its card. */
export interface TopView {
  best: HitRow;
  songs: TrackRow[];
}

export type SearchStatus =
  | 'idle'
  | 'loading'
  | 'results'
  | 'noResults'
  | 'offline'
  | 'unexpected'
  | 'blocked'
  | 'paused'
  | 'changed';

/** A search and what Rust found for it. */
export interface SearchView {
  /** Grows with every change. */
  revision: number;
  /** The query last submitted. */
  query: string;
  filter: SourceFilter;
  /** The type chip. */
  kind: SearchKind;
  status: SearchStatus;
  /** Where each service stands; `idle` when it is not part of this search. */
  youtube: SearchStatus;
  soundcloud: SearchStatus;
  spotify: SearchStatus;
  top: TopView | null;
  tracks: TrackRow[];
  albums: HitRow[];
  artists: HitRow[];
  playlists: HitRow[];
}

export interface CatalogBridge {
  getHome(source: SourceKind | null): Promise<HomeView>;
  /** Builds the recommendation rows from what the library holds. Sends nothing to a service. */
  getHomeRecs(): Promise<HomeRecs>;
  /** Builds Discover from what the library holds. Sends nothing to a service. */
  getDiscover(source: SourceKind | null): Promise<DiscoverView>;
  /** The search Rust remembers, with its results. */
  getSearch(): Promise<SearchView>;
  /** The only thing that sends a search. The outcome arrives as events. */
  submitSearch(query: string, filter: SourceFilter): Promise<void>;
  /** Switches the chip. Sends nothing to a service. The outcome arrives as an event. */
  setSearchFilter(filter: SourceFilter): Promise<void>;
  /**
   * A type chip. Rust shows what that chip already found or makes its one
   * request; the outcome arrives as events.
   */
  setSearchKind(kind: SearchKind): Promise<void>;
  /**
   * The page of the hit the Hit route shows, with its songs, from what Rust holds or from one
   * request to the service, which only Rust makes.
   */
  getHitPage(id: string, retry: boolean): Promise<HitPage>;
  onSearchChanged(handler: (view: SearchView) => void): Promise<() => void>;
}

/** Must match the name in src-tauri/src/ipc/search.rs. */
const SEARCH_CHANGED = 'search-changed';

export const catalogBridge: CatalogBridge = {
  getHome: (source) => invoke<HomeView>('get_home', { source }),
  getHomeRecs: () => invoke<HomeRecs>('get_home_recs'),
  getDiscover: (source) => invoke<DiscoverView>('get_discover', { source }),
  getSearch: () => invoke<SearchView>('get_search'),
  submitSearch: (query, filter) => invoke('submit_search', { query, filter }),
  setSearchFilter: (filter) => invoke('set_search_filter', { filter }),
  setSearchKind: (kind) => invoke('set_search_kind', { kind }),
  getHitPage: (id, retry) => invoke<HitPage>('get_hit_page', { id, retry }),
  onSearchChanged: (handler) =>
    listen<SearchView>(SEARCH_CHANGED, (event) => handler(event.payload)),
};
