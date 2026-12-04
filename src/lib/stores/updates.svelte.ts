import { setFailure } from '../errors';
import type { Bridge } from '../ipc';

/** Whether Rust keeps yt-dlp current. Only Rust talks to GitHub. */
export class UpdatesStore {
  /** `null` until Rust has answered. */
  ytdlpAutoUpdate = $state.raw<boolean | null>(null);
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
      const enabled = await this.#bridge.getYtdlpAutoUpdate();
      if (changes === this.#changes) this.ytdlpAutoUpdate = enabled;
    } catch (error) {
      setFailure(this, error);
    }
    return () => {};
  }

  async setYtdlpAutoUpdate(enabled: boolean): Promise<void> {
    this.#changes += 1;
    try {
      this.ytdlpAutoUpdate = await this.#bridge.setYtdlpAutoUpdate(enabled);
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
