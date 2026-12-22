import { SvelteMap } from 'svelte/reactivity';
import { setFailure } from '../errors';
import type {
  Bridge,
  IgnoredPlaylist,
  PlaylistsChanged,
  PlaylistSummary,
  PullPlaylistResult,
  TrackRow,
  TrackSlice,
} from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/** The song a person is choosing a playlist for. */
export interface Pick {
  trackId: string;
  title: string;
}

/**
 * A mirror of the local playlists Rust keeps. The list of playlists follows its
 * events; the entries of a playlist stay in Rust and come as slices.
 */
export class PlaylistsStore {
  /** `null` until Rust has said, so "no playlists yet" is not shown too early. */
  playlists = $state.raw<PlaylistSummary[] | null>(null);
  /** The song being added to a playlist, while the choice is open. */
  picking = $state.raw<Pick | null>(null);
  /** The playlists that are hidden, once Settings has asked. */
  hidden = $state.raw<PlaylistSummary[] | null>(null);
  /** The deleted imported playlists updates skip, once Settings has asked. */
  ignored = $state.raw<IgnoredPlaylist[] | null>(null);
  /** A Rename asked for from the sidebar, taken up by the playlist page. */
  requested = $state.raw<{ id: string; action: 'rename' } | null>(null);
  /** The playlist whose deletion is being confirmed, while the question is open. */
  deleting = $state.raw<string | null>(null);
  /** Whether Rust is deleting the playlist being confirmed. */
  removing = $state.raw(false);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  /** For each playlist, the revision of the event that last changed it. */
  readonly #versions = new SvelteMap<string, number>();
  #seen = -1;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let stop = () => {};
    try {
      // Listen first, so a change made while the list is in flight still arrives.
      stop = await this.#bridge.onPlaylistsChanged((change) => this.#apply(change));
      this.#apply(await this.#bridge.getPlaylists());
    } catch (error) {
      setFailure(this, error);
    }
    return () => stop();
  }

  find(id: string): PlaylistSummary | undefined {
    return this.playlists?.find((playlist) => playlist.id === id);
  }

  /** Changes whenever the playlist's name or entries do. */
  version(id: string): number {
    return this.#versions.get(id) ?? 0;
  }

  /**
   * A new window onto one playlist's entries, for one version of it. `learn` is
   * told the rows of each slice that arrives.
   */
  windowOf(
    id: string,
    total: number | null = null,
    learn?: (held: TrackRow[]) => void,
  ): TrackWindow {
    return new TrackWindow(
      this.#slicesOf((offset, limit) => this.#bridge.getPlaylistSlice(id, offset, limit), learn),
      total,
    );
  }

  /** Asks for slices of the entries `text` leaves of one playlist. */
  findIn(id: string, text: string, learn?: (held: TrackRow[]) => void) {
    return this.#slicesOf(
      (offset, limit) => this.#bridge.findInPlaylist(id, text, offset, limit),
      learn,
    );
  }

  /** `ask`, with its failures told of once for each place asked about. */
  #slicesOf(
    ask: (offset: number, limit: number) => Promise<TrackSlice>,
    learn?: (held: TrackRow[]) => void,
  ) {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- closure-local failure tracker, never read reactively
    const failedOffsets = new Set<number>();
    return async (offset: number, limit: number) => {
      try {
        const slice = await ask(offset, limit);
        failedOffsets.delete(offset);
        this.error = null;
        learn?.(slice.tracks);
        return slice;
      } catch (error) {
        if (!failedOffsets.has(offset)) {
          failedOffsets.add(offset);
          setFailure(this, error);
        }
        throw error;
      }
    };
  }

  /** Makes a playlist and says which. The list follows the event. */
  async create(name: string): Promise<PlaylistSummary | null> {
    try {
      const made = await this.#bridge.createPlaylist(name);
      this.error = null;
      return made;
    } catch (error) {
      setFailure(this, error);
      return null;
    }
  }

  /** Makes a playlist of what plays and what comes next, and says which. */
  async saveQueue(name: string): Promise<PlaylistSummary | null> {
    try {
      const made = await this.#bridge.saveQueueAsPlaylist(name);
      this.error = null;
      return made;
    } catch (error) {
      setFailure(this, error);
      return null;
    }
  }

  rename(id: string, name: string): Promise<boolean> {
    return this.#send(() => this.#bridge.renamePlaylist(id, name));
  }

  async remove(id: string): Promise<boolean> {
    const done = await this.#send(() => this.#bridge.deletePlaylist(id));
    if (done && this.ignored !== null) await this.loadManaged();
    return done;
  }

  /** Opens the question whether to delete this playlist. */
  askDelete(id: string) {
    this.error = null;
    this.deleting = id;
  }

  cancelDelete() {
    if (this.removing) return;
    this.deleting = null;
    this.error = null;
  }

  /** Deletes the playlist being asked about. The question stays open, with the reason, if it fails. */
  async confirmDelete(): Promise<boolean> {
    const id = this.deleting;
    if (id === null || this.removing) return false;
    this.removing = true;
    try {
      const done = await this.remove(id);
      if (done) this.deleting = null;
      return done;
    } finally {
      this.removing = false;
    }
  }

  /** Whether Rust took the song in. */
  add(id: string, trackId: string): Promise<boolean> {
    return this.#send(() => this.#bridge.addToPlaylist(id, trackId));
  }

  /** The number to undo the removal by, or `null` when nothing was taken out. */
  async removeEntry(id: string, position: number, trackId: string): Promise<number | null> {
    let removal: number | null = null;
    await this.#send(async () => {
      removal = await this.#bridge.removeFromPlaylist(id, position, trackId);
    });
    return removal;
  }

  /** Whether Rust took the undo; if not, the reason is on `error`. */
  undoRemoval(removal: number): Promise<boolean> {
    return this.#send(() => this.#bridge.undoPlaylistRemoval(removal));
  }

  /**
   * Reads an imported playlist again at its service and adds only the songs it
   * lacks. What Rust did, or `null` if it could not; the reason is on `error`.
   * The list and the page follow Rust's event.
   */
  async pull(id: string): Promise<PullPlaylistResult | null> {
    try {
      const result = await this.#bridge.pullPlaylistUpdates(id);
      this.error = null;
      return result;
    } catch (error) {
      setFailure(this, error);
      return null;
    }
  }

  /** Moves the entry at `from` to the place `to`. */
  moveEntry(id: string, from: number, to: number, trackId: string): Promise<boolean> {
    return this.#send(() => this.#bridge.movePlaylistEntry(id, from, to, trackId));
  }

  /** Hides a playlist from the sidebar and the lists, or shows it again. */
  async setHidden(id: string, hidden: boolean): Promise<boolean> {
    const done = await this.#send(() => this.#bridge.setPlaylistHidden(id, hidden));
    if (done && this.hidden !== null) await this.loadManaged();
    return done;
  }

  /** Lets the next update import a deleted playlist again. */
  async restoreIgnored(item: IgnoredPlaylist): Promise<boolean> {
    const done = await this.#send(() =>
      this.#bridge.unignorePlaylist(item.kind, item.remoteId),
    );
    if (done) await this.loadManaged();
    return done;
  }

  /** Asks Rust for the hidden and the ignored playlists, to show in Settings. */
  async loadManaged(): Promise<void> {
    try {
      const [hidden, ignored] = await Promise.all([
        this.#bridge.getHiddenPlaylists(),
        this.#bridge.getIgnoredPlaylists(),
      ]);
      this.hidden = hidden;
      this.ignored = ignored;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Opens the choice of a playlist for this song. */
  choose(pick: Pick) {
    this.picking = pick;
  }

  stopChoosing() {
    this.picking = null;
  }

  /** An older event than one already heard of is not news. */
  #apply(change: PlaylistsChanged) {
    if (change.revision < this.#seen) return;
    this.#seen = change.revision;
    this.playlists = change.playlists;
    if (change.changed !== null) this.#versions.set(change.changed, change.revision);
  }

  async #send(command: () => Promise<void>): Promise<boolean> {
    try {
      await command();
      this.error = null;
      return true;
    } catch (error) {
      setFailure(this, error);
      return false;
    }
  }
}
