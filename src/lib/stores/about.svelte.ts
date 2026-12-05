import { setFailure } from '../errors';
import type { AboutInfo, Bridge } from '../ipc';

/** Local versions and the bundled licences folder shown in Settings -> About. */
export class AboutStore {
  info = $state.raw<AboutInfo | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  async connect(): Promise<void> {
    try {
      this.info = await this.#bridge.getAboutInfo();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  async openLicensesFolder(): Promise<void> {
    try {
      await this.#bridge.openLicensesFolder();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
