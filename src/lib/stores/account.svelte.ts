import type { AccountStatus, Bridge, DisconnectFailure } from '../ipc';
import { FailableStore } from './base.svelte';

/** Whether YouTube Music is connected, as Rust reports it. */
export class AccountStore extends FailableStore {
  status = $state.raw<AccountStatus | null>(null);

  readonly #bridge: Bridge;
  // An event that beats the first answer is newer than that answer.
  #changes = 0;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const listeners: (() => void)[] = [];
    try {
      listeners.push(await this.#bridge.onAccountChanged((status) => this.#apply(status)));
      listeners.push(await this.#bridge.onSignInFailed((reason) => this.fail(reason)));
      const changes = this.#changes;
      const status = await this.#bridge.getAccountStatus();
      if (changes === this.#changes) this.status = status;
    } catch (error) {
      this.fail(error);
    }
    return () => {
      for (const stop of listeners) stop();
    };
  }

  signIn(): Promise<void> {
    return this.run(() => this.#bridge.signIn());
  }

  disconnect(): Promise<void> {
    return this.run(() => this.#bridge.disconnect());
  }

  disconnectAllServices(): Promise<DisconnectFailure[]> {
    return this.#bridge.disconnectAllServices();
  }

  #apply(status: AccountStatus) {
    this.#changes += 1;
    this.status = status;
    if (status === 'connected') this.error = null;
  }
}
