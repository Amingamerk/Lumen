import { describeError } from '../errors';
import type { Bridge } from '../ipc';

/** Where a backup's outcome is said: the app's notice. */
export interface Notices {
  /** A confirmation that goes by itself. */
  say(message: string): void;
  /** A failure, which stays until dismissed. */
  warn(message: string): void;
}

/**
 * Library backups. Rust makes them (daily, before a migration, on request);
 * this only asks for one, shows the folder and says when one failed.
 */
export class BackupsStore {
  /** A backup asked for is running. */
  busy = $state.raw(false);

  readonly #bridge: Bridge;
  #notices: Notices | null = null;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /**
   * Starts following failures of the backups Rust makes on its own, including
   * one that happened before the window was listening.
   */
  async connect(notices: Notices): Promise<() => void> {
    this.#notices = notices;
    const stops: (() => void)[] = [];
    try {
      // Listen first, so a failure while the question is in flight still arrives.
      stops.push(await this.#bridge.onBackupFailed((reason) => this.#failed(reason)));
      const missed = await this.#bridge.takeBackupProblem();
      if (missed !== null) this.#failed(missed);
    } catch (error) {
      this.#failed(describeError(error));
    }
    return () => {
      for (const stop of stops) stop();
    };
  }

  async backUpNow(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      const file = await this.#bridge.backUpLibrary();
      this.#notices?.say(`Backed up the library as ${file}`);
    } catch (error) {
      this.#failed(describeError(error));
    } finally {
      this.busy = false;
    }
  }

  async openFolder(): Promise<void> {
    try {
      await this.#bridge.openBackupsFolder();
    } catch (error) {
      this.#notices?.warn(`The backups folder could not be opened: ${describeError(error)}`);
    }
  }

  #failed(reason: string) {
    this.#notices?.warn(`The backup failed: ${reason}`);
  }
}
