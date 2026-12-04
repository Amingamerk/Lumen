import { setFailure } from '../errors';
import type { Bridge } from '../ipc';

/** Where Lumen's log files are. Rust opens the folder; the webview opens no path. */
export class LogsStore {
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  async openFolder(): Promise<void> {
    try {
      await this.#bridge.openLogsFolder();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
