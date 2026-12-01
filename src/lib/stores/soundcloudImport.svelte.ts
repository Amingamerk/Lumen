import { describeError } from '../errors';
import type { Bridge, SoundcloudImport } from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/**
 * A mirror of the SoundCloud import Rust runs. The imported songs stay in Rust.
 */
export class SoundcloudImportStore {
  status = $state.raw<SoundcloudImport | null>(null);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let stop = () => {};
    try {
      // Listen first, so a step made while the answer is in flight still arrives.
      stop = await this.#bridge.onSoundcloudImportChanged((status) => this.#apply(status));
      this.#apply(await this.#bridge.getSoundcloudImport());
    } catch (error) {
      this.error = describeError(error);
    }
    return () => stop();
  }

  /** Starts a new import or goes on with the unfinished one. */
  start(): Promise<void> {
    return this.#send(() => this.#bridge.importFromSoundcloud());
  }

  cancel(): Promise<void> {
    return this.#send(() => this.#bridge.cancelSoundcloudImport());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(async (offset, limit) => {
      try {
        const slice = await this.#bridge.getSoundcloudSlice(offset, limit);
        this.error = null;
        return slice;
      } catch (error) {
        this.error = describeError(error);
        throw error;
      }
    }, total);
  }

  #apply(status: SoundcloudImport) {
    if (!this.status || status.revision > this.status.revision) this.status = status;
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
