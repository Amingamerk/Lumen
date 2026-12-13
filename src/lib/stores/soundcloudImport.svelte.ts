import { setFailure } from '../errors';
import type { Bridge, SoundcloudImport } from '../ipc';
import { TrackWindow } from './trackWindow.svelte';

/**
 * A mirror of the SoundCloud import Rust runs. The imported songs stay in Rust.
 */
export class SoundcloudImportStore {
  status = $state.raw<SoundcloudImport | null>(null);
  /** Told each newer status, so no step of an update is missed. */
  onstatus: ((status: SoundcloudImport) => void) | null = null;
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
    let stop = () => {};
    try {
      // Listen first, so a step made while the answer is in flight still arrives.
      stop = await this.#bridge.onSoundcloudImportChanged((status) => this.#apply(status));
      this.#apply(await this.#bridge.getSoundcloudImport());
    } catch (error) {
      this.#failCommand(error);
    }
    return () => stop();
  }

  /** Starts a new import or goes on with the unfinished one. */
  start(): Promise<void> {
    return this.#send(() => this.#bridge.importFromSoundcloud());
  }

  /** Reads only what is new since the last import. */
  update(): Promise<void> {
    return this.#send(() => this.#bridge.updateFromSoundcloud());
  }

  cancel(): Promise<void> {
    return this.#send(() => this.#bridge.cancelSoundcloudImport());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(async (offset, limit) => {
      try {
        const slice = await this.#bridge.getSoundcloudSlice(offset, limit);
        this.#clearSliceFailure();
        return slice;
      } catch (error) {
        this.#failSlice(error);
        throw error;
      }
    }, total);
  }

  #apply(status: SoundcloudImport) {
    if (this.status && status.revision <= this.status.revision) return;
    this.status = status;
    this.onstatus?.(status);
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.#clearCommandFailure();
    } catch (error) {
      this.#failCommand(error);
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
