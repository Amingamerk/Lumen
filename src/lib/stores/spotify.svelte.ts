import { describeError } from '../errors';
import type { Bridge, Matching, SpotifyImport } from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/**
 * A mirror of the Spotify import Rust runs, and of the matching that makes its
 * songs playable. The imported songs stay in Rust.
 */
export class SpotifyStore {
  status = $state.raw<SpotifyImport | null>(null);
  matching = $state.raw<Matching | null>(null);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    try {
      // Listen first, so a step made while the answer is in flight still arrives.
      stops.push(await this.#bridge.onSpotifyImportChanged((status) => this.#apply(status)));
      this.#apply(await this.#bridge.getSpotifyImport());
      stops.push(await this.#bridge.onMatchingChanged((status) => this.#applyMatching(status)));
      this.#applyMatching(await this.#bridge.getMatching());
    } catch (error) {
      this.error = describeError(error);
    }
    return () => stops.forEach((stop) => stop());
  }

  /** Starts a new import or goes on with the unfinished one. */
  start(): Promise<void> {
    return this.#send(() => this.#bridge.importFromSpotify());
  }

  cancel(): Promise<void> {
    return this.#send(() => this.#bridge.cancelSpotifyImport());
  }

  resumeMatching(): Promise<void> {
    return this.#send(() => this.#bridge.resumeMatching());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(async (offset, limit) => {
      try {
        return await this.#bridge.getSpotifySlice(offset, limit);
      } catch (error) {
        this.error = describeError(error);
        throw error;
      }
    }, total);
  }

  #apply(status: SpotifyImport) {
    if (!this.status || status.revision > this.status.revision) this.status = status;
  }

  #applyMatching(status: Matching) {
    if (!this.matching || status.revision > this.matching.revision) this.matching = status;
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      this.error = describeError(error);
    }
  }
}
