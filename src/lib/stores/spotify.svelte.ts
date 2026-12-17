import type { Bridge, Candidate, Matching, ReviewRow, SpotifyImport } from '../ipc';
import { DualFailureStore, connectAndSync } from './base.svelte';
import { TrackWindow } from './trackWindow.svelte';

/**
 * A mirror of the Spotify import Rust runs, and of the matching that makes its
 * songs playable. The imported songs stay in Rust.
 */
export class SpotifyStore extends DualFailureStore {
  status = $state.raw<SpotifyImport | null>(null);
  /** Told each newer status, so no step of an update is missed. */
  onstatus: ((status: SpotifyImport) => void) | null = null;
  matching = $state.raw<Matching | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops = await Promise.all([
      connectAndSync(
        (apply) => this.#bridge.onSpotifyImportChanged(apply),
        () => this.#bridge.getSpotifyImport(),
        (status) => this.#apply(status),
        (error) => this.failCommand(error),
      ),
      connectAndSync(
        (apply) => this.#bridge.onMatchingChanged(apply),
        () => this.#bridge.getMatching(),
        (status) => this.#applyMatching(status),
        (error) => this.failCommand(error),
      ),
    ]);
    return () => stops.forEach((stop) => stop());
  }

  /** Starts a new import or goes on with the unfinished one. */
  start(): Promise<boolean> {
    return this.runCommand(() => this.#bridge.importFromSpotify());
  }

  /** Reads only what is new since the last import. */
  update(): Promise<boolean> {
    return this.runCommand(() => this.#bridge.updateFromSpotify());
  }

  cancel(): Promise<boolean> {
    return this.runCommand(() => this.#bridge.cancelSpotifyImport());
  }

  resumeMatching(): Promise<boolean> {
    return this.runCommand(() => this.#bridge.resumeMatching());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(
      this.trackSlice((offset, limit) => this.#bridge.getSpotifySlice(offset, limit)),
      total,
    );
  }

  /** A new window onto the review list. */
  reviews(): TrackWindow<ReviewRow> {
    return new TrackWindow(
      this.trackSlice((offset, limit) => this.#bridge.getReviewSlice(offset, limit)),
    );
  }

  playMatch(trackId: string, video: string): Promise<boolean> {
    return this.runCommand(() => this.#bridge.playMatch(trackId, video));
  }

  /** Whether Rust took it, as for the other commands here. */
  acceptMatch(trackId: string, video: string): Promise<boolean> {
    return this.runCommand(() => this.#bridge.acceptMatch(trackId, video));
  }

  keepSpotifyMatch(trackId: string): Promise<boolean> {
    return this.runCommand(() => this.#bridge.keepSpotifyMatch(trackId));
  }

  playSpotifyMatch(trackId: string): Promise<boolean> {
    return this.runCommand(() => this.#bridge.playSpotifyMatch(trackId));
  }

  /** Rejects with why the search could not be made, for the one asking to show. */
  searchReplacements(query: string): Promise<Candidate[]> {
    return this.#bridge.searchReplacements(query);
  }

  replaceMatch(trackId: string, video: string): Promise<void> {
    return this.#bridge.replaceMatch(trackId, video);
  }

  #apply(status: SpotifyImport) {
    if (this.status && status.revision <= this.status.revision) return;
    this.status = status;
    this.onstatus?.(status);
  }

  #applyMatching(status: Matching) {
    if (!this.matching || status.revision > this.matching.revision) this.matching = status;
  }
}
