import { setFailure } from '../errors';
import type { Bridge } from '../ipc';

/** Whether closing the window keeps Lumen playing in the tray. */
export class TrayStore {
  /** `null` until Rust has answered. */
  closeToTray = $state.raw<boolean | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  /** Counts changes, so an older answer never overwrites a newer switch. */
  #changes = 0;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Asks once. Only this window changes the switch, so there is nothing to follow. */
  async connect(): Promise<() => void> {
    const changes = this.#changes;
    try {
      const enabled = await this.#bridge.getCloseToTray();
      if (changes === this.#changes) this.closeToTray = enabled;
    } catch (error) {
      setFailure(this, error);
    }
    return () => {};
  }

  async setCloseToTray(enabled: boolean): Promise<void> {
    this.#changes += 1;
    try {
      this.closeToTray = await this.#bridge.setCloseToTray(enabled);
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
