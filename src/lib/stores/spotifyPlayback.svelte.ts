import type { Bridge, SpotifyPlayback } from '../ipc';
import { FailableStore, connectAndSync } from './base.svelte';

/** The separate Spotify playback account, as Rust reports it. */
export class SpotifyPlaybackStore extends FailableStore {
  status = $state.raw<SpotifyPlayback | null>(null);
  /** The switch for playing through the web player; `null` until Rust says. */
  webPlayback = $state.raw<boolean | null>(null);

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Whether Spotify songs can play on the account. */
  get playable(): boolean {
    return (this.status?.connected ?? false) && this.webPlayback !== false;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    let switchEventSeen = false;
    const stops = await Promise.all([
      connectAndSync(
        (apply) => this.#bridge.onSpotifyPlaybackChanged(apply),
        () => this.#bridge.getSpotifyPlayback(),
        (status) => this.#apply(status),
        (error) => this.fail(error),
      ),
      connectAndSync(
        (apply) => this.#bridge.onSpotifyWebPlaybackChanged(apply),
        () => this.#bridge.getSpotifyWebPlayback(),
        (enabled, fromEvent) => {
          if (fromEvent) {
            switchEventSeen = true;
            this.webPlayback = enabled;
          } else if (!switchEventSeen) {
            this.webPlayback = enabled;
          }
        },
        (error) => this.fail(error),
      ),
    ]);
    return () => stops.forEach((stop) => stop());
  }

  /** Opens the login window. The outcome arrives as events. */
  logIn(): Promise<void> {
    return this.run(() => this.#bridge.connectSpotifyPlayback());
  }

  disconnect(): Promise<void> {
    return this.run(() => this.#bridge.disconnectSpotifyPlayback());
  }

  setWebPlayback(enabled: boolean): Promise<void> {
    return this.run(async () => {
      this.webPlayback = await this.#bridge.setSpotifyWebPlayback(enabled);
    });
  }

  /** Events and answers can overtake each other; the revision tells them apart. */
  #apply(status: SpotifyPlayback) {
    if (status.revision > (this.status?.revision ?? -1)) this.status = status;
  }
}
