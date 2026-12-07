import { setFailure } from '../errors';
import type { Bridge, SpotifyPlayback } from '../ipc';

/** The separate Spotify playback account, as Rust reports it. */
export class SpotifyPlaybackStore {
  status = $state.raw<SpotifyPlayback | null>(null);
  /** The switch for playing through the web player; `null` until Rust says. */
  webPlayback = $state.raw<boolean | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Whether Spotify songs can play on the account. */
  get playable(): boolean {
    return (this.status?.connected ?? false) && this.webPlayback !== false;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let stop = () => {};
    let stopSwitch = () => {};
    try {
      // Listen first, so a change made while the answer is in flight still arrives.
      stop = await this.#bridge.onSpotifyPlaybackChanged((status) => this.#apply(status));
      this.#apply(await this.#bridge.getSpotifyPlayback());
      stopSwitch = await this.#bridge.onSpotifyWebPlaybackChanged((enabled) => {
        this.webPlayback = enabled;
      });
      this.webPlayback = await this.#bridge.getSpotifyWebPlayback();
    } catch (error) {
      setFailure(this, error);
    }
    return () => {
      stop();
      stopSwitch();
    };
  }

  /** Opens the login window. The outcome arrives as events. */
  logIn(): Promise<void> {
    return this.#send(() => this.#bridge.connectSpotifyPlayback());
  }

  disconnect(): Promise<void> {
    return this.#send(() => this.#bridge.disconnectSpotifyPlayback());
  }

  setWebPlayback(enabled: boolean): Promise<void> {
    return this.#send(async () => {
      this.webPlayback = await this.#bridge.setSpotifyWebPlayback(enabled);
    });
  }

  async #send(command: () => Promise<void>): Promise<void> {
    try {
      await command();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #apply(status: SpotifyPlayback) {
    if (status.revision > (this.status?.revision ?? -1)) this.status = status;
  }
}
