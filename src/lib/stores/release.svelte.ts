import { setFailure } from '../errors';
import type { AvailableUpdate, Bridge } from '../ipc';

/** A newer release, as Rust found it. Only Rust talks to GitHub. */
export class ReleaseStore {
  /** `null` when there is none, or the notice was dismissed. */
  update = $state.raw<AvailableUpdate | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  #dismissed = false;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  async connect(): Promise<() => void> {
    const show = (update: AvailableUpdate | null) => {
      if (update && !this.#dismissed) this.update = update;
    };
    try {
      const stop = await this.#bridge.onUpdateAvailable(show);
      show(await this.#bridge.getAvailableUpdate());
      return stop;
    } catch (error) {
      setFailure(this, error);
      return () => {};
    }
  }

  async view(): Promise<void> {
    try {
      await this.#bridge.openReleasePage();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Until the next start. */
  dismiss(): void {
    this.#dismissed = true;
    this.update = null;
  }
}
