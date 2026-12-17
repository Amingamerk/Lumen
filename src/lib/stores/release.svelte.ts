import { setFailure } from '../errors';
import type { AvailableUpdate, Bridge } from '../ipc';

/** A newer release, as Rust found it. Only Rust talks to GitHub. */
export class ReleaseStore {
  /** `null` when there is none, or the notice was dismissed. */
  update = $state.raw<AvailableUpdate | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  /** The version whose notice was closed; a newer one shows again. */
  #dismissed: string | null = null;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  async connect(): Promise<() => void> {
    const show = (update: AvailableUpdate | null) => {
      if (update && update.version !== this.#dismissed) this.update = update;
    };
    let stop = () => {};
    try {
      stop = await this.#bridge.onUpdateAvailable(show);
      show(await this.#bridge.getAvailableUpdate());
    } catch (error) {
      setFailure(this, error);
    }
    return () => stop();
  }

  async view(): Promise<void> {
    try {
      await this.#bridge.openReleasePage();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Until a newer release, or the next start. */
  dismiss(): void {
    if (this.update) this.#dismissed = this.update.version;
    this.update = null;
  }
}
