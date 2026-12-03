// Search view and factory helpers
import type {
  SourceFilter,
  SearchView,
} from '../ipc';
import { tracks } from './fixtures';

/** The same results whatever is asked: matching is Rust's job, and tested there. */
export function searchView(
  query: string,
  filter: SourceFilter,
  overrides: Partial<SearchView> = {},
): SearchView {
  return {
    revision: 0,
    query,
    filter,
    kind: 'all',
    status: 'results',
    youtube: overrides.status ?? 'results',
    soundcloud: 'idle',
    spotify: 'idle',
    top: null,
    tracks: tracks(),
    albums: [],
    artists: [],
    playlists: [],
    ...overrides,
  };
}
