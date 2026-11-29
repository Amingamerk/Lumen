import { describeError } from '../errors';
import type { Bridge, SoundcloudStatus } from '../ipc';

/** The SoundCloud account and its gate, as Rust reports them. */
export class SoundcloudStore {
  status = $state.raw<SoundcloudStatus | null>(null);
  error = $state.raw<string | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let stop = () => {};
    try {
      stop = await this.#bridge.onSoundcloudChanged((status) => this.#apply(status));
      this.#apply(await this.#bridge.getSoundcloudStatus());
    } catch (error) {
      this.error = describeError(error);
    }
    return () => stop();
  }

  /** Opens the login window. The outcome arrives as events. */
  logIn(): Promise<void> {
    return this.#send(() => this.#bridge.connectSoundcloud());
  }

  disconnect(): Promise<void> {
    return this.#send(() => this.#bridge.disconnectSoundcloud());
  }

  check(): Promise<void> {
    return this.#send(() => this.#bridge.checkSoundcloud());
  }

  resume(): Promise<void> {
    return this.#send(() => this.#bridge.resumeSoundcloud());
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      this.error = describeError(error);
    }
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #apply(status: SoundcloudStatus) {
    if (status.revision > (this.status?.revision ?? -1)) this.status = status;
  }
}
