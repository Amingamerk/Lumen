import { setFailure } from '../errors';
import type { Bridge } from '../ipc';

/** Whether the window is the mini player. Rust decides; this mirrors it. */
export class MiniPlayerStore {
  on = $state.raw(false);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let disconnect = () => {};
    let heard = false;
    try {
      // Listen first, so a change made while the first answer is on its way wins.
      disconnect = await this.#bridge.onMiniPlayerChanged((on) => {
        heard = true;
        this.on = on;
      });
      const on = await this.#bridge.getMiniPlayer();
      if (!heard) this.on = on;
    } catch (error) {
      setFailure(this, error);
    }
    return disconnect;
  }

  /** Asks Rust to give the normal window back. */
  leave(): Promise<void> {
    return this.#send(() => this.#bridge.setMiniPlayer(false));
  }

  /** Lets the mouse move the window, from a press on the mini player's background. */
  drag(): Promise<void> {
    return this.#send(() => this.#bridge.dragMiniPlayer());
  }

  async #send(command: () => Promise<unknown>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
