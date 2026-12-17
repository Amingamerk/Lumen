import { setFailure } from '../errors';
import type { Bridge, Candidate, Matching, ReviewRow, SpotifyImport } from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/**
 * A mirror of the Spotify import Rust runs, and of the matching that makes its
 * songs playable. The imported songs stay in Rust.
 */
export class SpotifyStore {
  status = $state.raw<SpotifyImport | null>(null);
  /** Told each newer status, so no step of an update is missed. */
  onstatus: ((status: SpotifyImport) => void) | null = null;
  matching = $state.raw<Matching | null>(null);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  #commandFailure: { error: string; failedAt: number } | null = null;
  #sliceFailure: { error: string; failedAt: number } | null = null;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    try {
      // Listen first, so a step made while the answer is in flight still arrives.
      await Promise.all([
        (async () => {
          stops.push(await this.#bridge.onSpotifyImportChanged((status) => this.#apply(status)));
          this.#apply(await this.#bridge.getSpotifyImport());
        })(),
        (async () => {
          stops.push(await this.#bridge.onMatchingChanged((status) => this.#applyMatching(status)));
          this.#applyMatching(await this.#bridge.getMatching());
        })(),
      ]);
    } catch (error) {
      this.#failCommand(error);
    }
    return () => stops.forEach((stop) => stop());
  }

  /** Starts a new import or goes on with the unfinished one. */
  start(): Promise<boolean> {
    return this.#send(() => this.#bridge.importFromSpotify());
  }

  /** Reads only what is new since the last import. */
  update(): Promise<boolean> {
    return this.#send(() => this.#bridge.updateFromSpotify());
  }

  cancel(): Promise<boolean> {
    return this.#send(() => this.#bridge.cancelSpotifyImport());
  }

  resumeMatching(): Promise<boolean> {
    return this.#send(() => this.#bridge.resumeMatching());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(async (offset, limit) => {
      try {
        const slice = await this.#bridge.getSpotifySlice(offset, limit);
        this.#clearSliceFailure();
        return slice;
      } catch (error) {
        this.#failSlice(error);
        throw error;
      }
    }, total);
  }

  /** A new window onto the review list. */
  reviews(): TrackWindow<ReviewRow> {
    return new TrackWindow(async (offset, limit) => {
      try {
        const slice = await this.#bridge.getReviewSlice(offset, limit);
        this.#clearSliceFailure();
        return slice;
      } catch (error) {
        this.#failSlice(error);
        throw error;
      }
    });
  }

  playMatch(trackId: string, video: string): Promise<boolean> {
    return this.#send(() => this.#bridge.playMatch(trackId, video));
  }

  /** Whether Rust took it, as for the other commands here. */
  acceptMatch(trackId: string, video: string): Promise<boolean> {
    return this.#send(() => this.#bridge.acceptMatch(trackId, video));
  }

  keepSpotifyMatch(trackId: string): Promise<boolean> {
    return this.#send(() => this.#bridge.keepSpotifyMatch(trackId));
  }

  playSpotifyMatch(trackId: string): Promise<boolean> {
    return this.#send(() => this.#bridge.playSpotifyMatch(trackId));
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

  async #send(command: () => Promise<void>): Promise<boolean> {
    try {
      await command();
      this.#clearCommandFailure();
      return true;
    } catch (error) {
      this.#failCommand(error);
      return false;
    }
  }

  #failCommand(error: unknown) {
    this.#commandFailure = setFailure(this, error);
  }

  #failSlice(error: unknown) {
    this.#sliceFailure = setFailure(this, error);
  }

  #clearCommandFailure() {
    this.#commandFailure = null;
    this.#showLatestFailure();
  }

  #clearSliceFailure() {
    this.#sliceFailure = null;
    this.#showLatestFailure();
  }

  #showLatestFailure() {
    const latest = [this.#commandFailure, this.#sliceFailure]
      .filter((failure) => failure !== null)
      .sort((left, right) => right.failedAt - left.failedAt)[0];
    this.error = latest?.error ?? null;
  }
}
