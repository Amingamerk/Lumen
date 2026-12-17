import type { Bridge, SoundcloudStatus } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** The SoundCloud account and its gate, as Rust reports them. */
export class SoundcloudStore extends FailableStore {
  status = $state.raw<SoundcloudStatus | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    return connectAndSync(
      (apply) => this.#bridge.onSoundcloudChanged(apply),
      () => this.#bridge.getSoundcloudStatus(),
      (status) => this.#apply(status),
      (error) => this.fail(error),
    );
  }

  /** Opens the login window. The outcome arrives as events. */
  logIn(): Promise<void> {
    return this.run(() => this.#bridge.connectSoundcloud());
  }

  disconnect(): Promise<void> {
    return this.run(() => this.#bridge.disconnectSoundcloud());
  }

  check(): Promise<void> {
    return this.run(() => this.#bridge.checkSoundcloud());
  }

  resume(): Promise<void> {
    return this.run(() => this.#bridge.resumeSoundcloud());
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #apply(status: SoundcloudStatus) {
    if (status.revision > (this.status?.revision ?? -1)) this.status = status;
  }
}
