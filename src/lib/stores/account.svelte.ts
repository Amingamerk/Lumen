import { setFailure } from '../errors';
import type { AccountStatus, Bridge, DisconnectFailure } from '../ipc';

/** Whether YouTube Music is connected, as Rust reports it. */
export class AccountStore {
  status = $state.raw<AccountStatus | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  // An event that beats the first answer is newer than that answer.
  #changes = 0;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const listeners: (() => void)[] = [];
    try {
      listeners.push(await this.#bridge.onAccountChanged((status) => this.#apply(status)));
      listeners.push(await this.#bridge.onSignInFailed((reason) => setFailure(this, reason)));
      const changes = this.#changes;
      const status = await this.#bridge.getAccountStatus();
      if (changes === this.#changes) this.status = status;
    } catch (error) {
      setFailure(this, error);
    }
    return () => {
      for (const stop of listeners) stop();
    };
  }

  signIn(): Promise<void> {
    return this.#send(() => this.#bridge.signIn());
  }

  disconnect(): Promise<void> {
    return this.#send(() => this.#bridge.disconnect());
  }

  disconnectAllServices(): Promise<DisconnectFailure[]> {
    return this.#bridge.disconnectAllServices();
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  #apply(status: AccountStatus) {
    this.#changes += 1;
    this.status = status;
    if (status === 'connected') this.error = null;
  }
}
