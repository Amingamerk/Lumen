import { SvelteSet } from 'svelte/reactivity';
import { setFailure } from '../errors';
import type {
  Bridge,
  LibraryArtist,
  LibrarySummary,
  ListeningStats,
  PlayList,
  SourceKind,
  StatsRange,
  TrackRow,
  TrackSlice,
} from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/** The tabs of the Library page. */
export type LibraryPart =
  | 'collections'
  | 'liked'
  | 'recent'
  | 'stats'
  | 'spotify'
  | 'soundcloud'
  | 'youtube'
  | 'review';

/** Maximum number of track IDs cached as having known like state. */
export const MAX_KNOWN_LIKES = 5000;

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
  /** Session-only private listening mode mirrored from Rust. */
  privateSession = $state.raw(false);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  readonly #liked = new SvelteSet<string>();
  /**
   * Songs whose like is known, mapped to the library revision when learned,
   * bounded as an LRU plain Map (never read reactively).
   */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- internal bounded LRU cache, never read reactively
  readonly #known = new Map<string, number>();
  /** Songs currently being queried via `getLikedIds`, to prevent duplicate IPC. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- internal in-flight tracker, never read reactively
  readonly #inFlight = new Set<string>();
  /** So only the latest ask for the artists is taken. */
  #artistAsks = 0;
  /** So an earlier snapshot does not overwrite a newer private session change. */
  #privateChanges = 0;
  /** The newest library event heard of. */
  #seen = 0;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    const privateSeq = this.#privateChanges;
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
      stops.push(
        await this.#bridge.onPrivateSessionChanged((enabled) => {
          this.#privateChanges += 1;
          this.privateSession = enabled;
        }),
      );
      const [summary, privateSession] = await Promise.all([
        this.#bridge.getLibrarySummary(),
        this.#bridge.getPrivateSession(),
      ]);
      // A summary older than an event already heard is not newer news.
      if (summary.revision >= this.#seen) {
        this.summary = summary;
        this.#seen = summary.revision;
      }
      if (privateSeq === this.#privateChanges) {
        this.privateSession = privateSession;
      }
    } catch (error) {
      setFailure(this, error);
    }
    return () => stops.forEach((stop) => stop());
  }

  /** Turns session-only private listening mode on or off in Rust. */
  async setPrivateSession(enabled: boolean): Promise<void> {
    this.#privateChanges += 1;
    try {
      this.privateSession = await this.#bridge.setPrivateSession(enabled);
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Fetches cross-service listening stats aggregated in SQLite. */
  listeningStats(range: StatsRange): Promise<ListeningStats> {
    return this.#bridge.getListeningStats(range);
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
    const unknown: string[] = [];
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- ephemeral local deduplication set
    const batch = new Set<string>();
    for (const id of trackIds) {
      if (batch.has(id) || this.#known.has(id) || this.#inFlight.has(id)) continue;
      batch.add(id);
      unknown.push(id);
    }
    if (unknown.length === 0) return;

    const seenBefore = this.#seen;
    for (const id of unknown) this.#inFlight.add(id);
    try {
      // eslint-disable-next-line svelte/prefer-svelte-reactivity -- ephemeral local lookup set
      const liked = new Set(await this.#bridge.getLikedIds(unknown));
      for (const id of unknown) {
        // An authoritative like event arrived while this query was in flight.
        const knownRevision = this.#known.get(id);
        if (knownRevision !== undefined && knownRevision > seenBefore) continue;
        this.#remember(id, seenBefore);
        if (liked.has(id)) this.#liked.add(id);
        else this.#liked.delete(id);
      }
    } catch (error) {
      setFailure(this, error);
    } finally {
      for (const id of unknown) this.#inFlight.delete(id);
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
      (held) => this.#learnLiked(held),
    );
  }

  /** Asks for slices of the liked songs `text` leaves. */
  findLiked(text: string) {
    return this.#reporting(async (offset, limit) => {
      const asked = this.revision;
      const slice = await this.#bridge.findInLiked(text, offset, limit);
      // After a like or unlike, this answer may name a song no longer liked. A
      // newer one is on its way.
      if (asked === this.revision) this.#learnLiked(slice.tracks);
      return slice;
    });
  }

  /** Every row of a list of liked songs is liked. */
  #learnLiked(held: TrackRow[]) {
    for (const { id } of held) {
      this.#remember(id, this.#seen);
      this.#liked.add(id);
    }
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
    return new TrackWindow(
      this.#reporting(async (offset, limit) => {
        const slice = await load(offset, limit);
        learn(slice.tracks);
        return slice;
      }),
      total,
    );
  }

  /** `load`, with the store's error kept in step with how it went. */
  #reporting(load: (offset: number, limit: number) => Promise<TrackSlice>) {
    return async (offset: number, limit: number) => {
      try {
        const slice = await load(offset, limit);
        this.error = null;
        return slice;
      } catch (error) {
        setFailure(this, error);
        throw error;
      }
    };
  }

  #likes(change: { revision: number; trackId: string; liked: boolean; likedCount: number }) {
    if (!this.#fresh(change.revision)) return;
    this.#remember(change.trackId, change.revision);
    if (change.liked) this.#liked.add(change.trackId);
    else this.#liked.delete(change.trackId);
    if (this.summary) this.summary = { ...this.summary, likedCount: change.likedCount };
    this.revision += 1;
  }

  #remember(id: string, revision: number) {
    if (this.#known.has(id)) this.#known.delete(id);
    this.#known.set(id, revision);
    while (this.#known.size > MAX_KNOWN_LIKES) {
      const oldest = this.#known.keys().next().value;
      if (oldest === undefined) break;
      this.#known.delete(oldest);
    }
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
