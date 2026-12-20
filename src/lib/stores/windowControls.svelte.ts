import type { Bridge } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** The borderless window's controls. Rust says whether it is maximized. */
export class WindowControlsStore extends FailableStore {
  maximized = $state.raw(false);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  connect(): Promise<() => void> {
    let heard = false;
    return connectAndSync(
      (apply) => this.#bridge.onWindowMaximizedChanged(apply),
      () => this.#bridge.isWindowMaximized(),
      (maximized, fromEvent) => {
        if (fromEvent) heard = true;
        if (fromEvent || !heard) this.maximized = maximized;
      },
      (error) => this.fail(error),
    );
  }

  minimize(): Promise<void> {
    return this.run(() => this.#bridge.minimizeWindow());
  }

  toggleMaximize(): Promise<void> {
    return this.run(() => this.#bridge.toggleMaximizeWindow());
  }

  close(): Promise<void> {
    return this.run(() => this.#bridge.closeWindow());
  }

  drag(): Promise<void> {
    return this.run(() => this.#bridge.startWindowDrag());
  }
}
