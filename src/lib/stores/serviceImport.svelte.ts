import type { SoundcloudImport, TrackSlice, YoutubeImport } from '../ipc';
import { DualFailureStore, connectAndSync } from './base.svelte';
import { TrackWindow } from './trackWindow.svelte';

/** Status shape shared by the YouTube Music and SoundCloud importers. */
export type ServiceImportStatus = YoutubeImport | SoundcloudImport;

export interface ServiceImportAdapter<Status extends { revision: number }> {
  onChanged(handler: (status: Status) => void): Promise<() => void>;
  get(): Promise<Status>;
  start(): Promise<void>;
  update(): Promise<void>;
  cancel(): Promise<void>;
  slice(offset: number, limit: number): Promise<TrackSlice>;
}

/**
 * A mirror of a service import Rust runs (YouTube Music or SoundCloud).
 * The imported songs stay in Rust.
 */
export class ServiceImportStore<Status extends ServiceImportStatus> extends DualFailureStore {
  status = $state.raw<Status | null>(null);
  /** Told each newer status, so no step of an update is missed. */
  onstatus: ((status: Status) => void) | null = null;

  readonly #adapter: ServiceImportAdapter<Status>;

  constructor(adapter: ServiceImportAdapter<Status>) {
    super();
    this.#adapter = adapter;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    return connectAndSync(
      (apply) => this.#adapter.onChanged(apply),
      () => this.#adapter.get(),
      (status) => this.#apply(status),
      (error) => this.failCommand(error),
    );
  }

  /** Starts a new import or goes on with the unfinished one. */
  async start(): Promise<void> {
    await this.runCommand(() => this.#adapter.start());
  }

  /** Reads only what is new since the last import. */
  async update(): Promise<void> {
    await this.runCommand(() => this.#adapter.update());
  }

  async cancel(): Promise<void> {
    await this.runCommand(() => this.#adapter.cancel());
  }

  /** A new window onto the imported songs, of which there are `total`. */
  songs(total: number): TrackWindow {
    return new TrackWindow(
      this.trackSlice((offset, limit) => this.#adapter.slice(offset, limit)),
      total,
    );
  }

  #apply(status: Status) {
    if (this.status && status.revision <= this.status.revision) return;
    this.status = status;
    this.onstatus?.(status);
  }
}
