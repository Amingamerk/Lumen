import type { Bridge } from '../ipc';
import { FailableStore } from './base.svelte';

/** Where Lumen's log files are. Rust opens the folder; the webview opens no path. */
export class LogsStore extends FailableStore {
  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  openFolder(): Promise<void> {
    return this.run(() => this.#bridge.openLogsFolder());
  }
}
