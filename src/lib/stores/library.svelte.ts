import { SvelteSet } from 'svelte/reactivity';
import { setFailure } from '../errors';
import type {
  Bridge,
  LibraryArtist,
  LibrarySummary,
  PlayList,
  SourceKind,
  TrackRow,
  TrackSlice,
} from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/** The tabs of the Library page. */
export type LibraryPart = 'collections' | 'liked' | 'recent' | 'spotify' | 'soundcloud' | 'youtube' | 'review';

/**
 * A mirror of the liked songs and the history Rust keeps. Which songs are liked
 * is learned for the ones on show only; the lists stay in Rust and come as
 * slices.
 */
export class LibraryStore {
  summary = $state.raw<LibrarySummary | null>(null);
  /** The Library tab Home last asked for, held until the Library page takes it. */
  part = $state<LibraryPart>('collections');
  /** Rises when a like or a play changes what the lists hold. */
  revision = $state.raw(0);
  /** The artists of the songs kept; `null` until asked for. */
  artists = $state.raw<LibraryArtist[] | null>(null);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  readonly #liked = new SvelteSet<string>();
  /** Songs whose like is known, so they are not asked about again. */
  readonly #known = new SvelteSet<string>();
  /** So only the latest ask for the artists is taken. */
  #artistAsks = 0;
  /** The newest library event heard of. */
  #seen = 0;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    try {
      // Listen first, so a change made while the summary is in flight still arrives.
      stops.push(await this.#bridge.onLikesChanged((change) => this.#likes(change)));
      stops.push(
        await this.#bridge.onHistoryChanged((change) => {
          if (!this.#fresh(change.revision)) return;
          if (this.summary) this.summary = { ...this.summary, playedCount: change.playedCount };
          this.revision += 1;
        }),
      );
      const summary = await this.#bridge.getLibrarySummary();
      // A summary older than an event already heard is not newer news.
      if (summary.revision >= this.#seen) {
        this.summary = summary;
        this.#seen = summary.revision;
      }
    } catch (error) {
      setFailure(this, error);
    }
    return () => stops.forEach((stop) => stop());
  }

  /** Asks Rust for the artists again, when a view shows them. */
  async loadArtists(): Promise<void> {
    const asked = ++this.#artistAsks;
    try {
      const artists = await this.#bridge.getLibraryArtists();
      if (asked === this.#artistAsks) this.artists = artists;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /**
   * The dominant colour of a track's cover, once its picture has loaded. A
   * failed ask counts as no colour: the placeholder tone stays.
   */
  async artworkColor(trackId: string): Promise<string | null> {
    try {
      return await this.#bridge.getArtworkColor(trackId);
    } catch {
      return null;
    }
  }

  isLiked(trackId: string): boolean {
    return this.#liked.has(trackId);
  }

  /** Learns which of the songs on show are liked. */
  async watch(trackIds: string[]): Promise<void> {
    const unknown = trackIds.filter((id) => !this.#known.has(id));
    if (unknown.length === 0) return;
    try {
      const liked = await this.#bridge.getLikedIds(unknown);
      for (const id of unknown) this.#known.add(id);
      for (const id of liked) this.#liked.add(id);
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Likes or unlikes. The change shows when Rust announces it. */
  toggle(trackId: string): Promise<void> {
    return this.#send(() =>
      this.isLiked(trackId)
        ? this.#bridge.unlikeTrack(trackId)
        : this.#bridge.likeTrack(trackId),
    );
  }

  /** Queues the whole list and plays from one of its rows, from `source` if one was picked. */
  play(list: PlayList, position: number, trackId: string, source?: SourceKind): Promise<void> {
    return this.#send(() => this.#bridge.playList(list, position, trackId, source));
  }

  /** The Library tab on show, so Home can open the one it links to. */
  go(part: LibraryPart): void {
    this.part = part;
  }

  /** A new window onto the liked songs. `total` is the length already known. */
  likedWindow(total: number | null = null): TrackWindow {
    return this.#window(
      total,
      (offset, limit) => this.#bridge.getLikedSlice(offset, limit),
      (held) => {
        // Every row of this list is liked.
        for (const { id } of held) {
          this.#known.add(id);
          this.#liked.add(id);
        }
      },
    );
  }

  /** A new window onto the songs played, the latest first. */
  recentWindow(total: number | null = null): TrackWindow {
    return this.#window(
      total,
      (offset, limit) => this.#bridge.getRecentSlice(offset, limit),
      (held) => void this.watch(held.map((row) => row.id)),
    );
  }

  #window(
    total: number | null,
    load: (offset: number, limit: number) => Promise<TrackSlice>,
    learn: (held: TrackRow[]) => void,
  ): TrackWindow {
    return new TrackWindow(async (offset, limit) => {
      try {
        const slice = await load(offset, limit);
        this.error = null;
        learn(slice.tracks);
        return slice;
      } catch (error) {
        setFailure(this, error);
        throw error;
      }
    }, total);
  }

  #likes(change: { revision: number; trackId: string; liked: boolean; likedCount: number }) {
    if (!this.#fresh(change.revision)) return;
    this.#known.add(change.trackId);
    if (change.liked) this.#liked.add(change.trackId);
    else this.#liked.delete(change.trackId);
    if (this.summary) this.summary = { ...this.summary, likedCount: change.likedCount };
    this.revision += 1;
  }

  /** Whether an event is newer than any heard of. */
  #fresh(revision: number): boolean {
    if (revision <= this.#seen) return false;
    this.#seen = revision;
    return true;
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
