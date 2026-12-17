import type { Bridge, ServiceStatus } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** The YouTube gate and session check, as Rust reports them. */
export class YoutubeStore extends FailableStore {
  status = $state.raw<ServiceStatus | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    return connectAndSync(
      (apply) => this.#bridge.onYoutubeStatusChanged(apply),
      () => this.#bridge.getYoutubeStatus(),
      (status) => this.#apply(status),
      (error) => this.fail(error),
    );
  }

  resume(): Promise<void> {
    return this.run(() => this.#bridge.resumeYoutube());
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #apply(status: ServiceStatus) {
    if (status.revision > (this.status?.revision ?? -1)) this.status = status;
  }
}
