import type { AvailableUpdate, Bridge } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** A newer release, as Rust found it. Only Rust talks to GitHub. */
export class ReleaseStore extends FailableStore {
  /** `null` when there is none, or the notice was dismissed. */
  update = $state.raw<AvailableUpdate | null>(null);

  readonly #bridge: Bridge;
  /** The version whose notice was closed; a newer one shows again. */
  #dismissed: string | null = null;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  connect(): Promise<() => void> {
    return connectAndSync(
      (show) => this.#bridge.onUpdateAvailable(show),
      () => this.#bridge.getAvailableUpdate(),
      (update) => {
        if (update && update.version !== this.#dismissed) this.update = update;
      },
      (error) => this.fail(error),
    );
  }

  view(): Promise<void> {
    return this.run(() => this.#bridge.openReleasePage());
  }

  /** Until a newer release, or the next start. */
  dismiss(): void {
    if (this.update) this.#dismissed = this.update.version;
    this.update = null;
  }
}
