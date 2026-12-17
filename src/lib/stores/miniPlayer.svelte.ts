import type { Bridge } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** Whether the window is the mini player. Rust decides; this mirrors it. */
export class MiniPlayerStore extends FailableStore {
  on = $state.raw(false);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    let heard = false;
    return connectAndSync(
      (apply) => this.#bridge.onMiniPlayerChanged(apply),
      () => this.#bridge.getMiniPlayer(),
      (on, fromEvent) => {
        if (fromEvent) {
          heard = true;
          this.on = on;
        } else if (!heard) {
          this.on = on;
        }
      },
      (error) => this.fail(error),
    );
  }

  /** Asks Rust to give the normal window back. */
  leave(): Promise<void> {
    return this.run(() => this.#bridge.setMiniPlayer(false));
  }

  /** Lets the mouse move the window, from a press on the mini player's background. */
  drag(): Promise<void> {
    return this.run(() => this.#bridge.dragMiniPlayer());
  }
}
