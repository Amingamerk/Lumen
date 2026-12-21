import type { Bridge } from '../ipc';
import { BooleanSettingStore } from './base.svelte';

/**
 * Whether Rust keeps yt-dlp current and whether it brings the library up to date
 * in the background. Only Rust talks to GitHub and to the services.
 */
export class UpdatesStore extends BooleanSettingStore {
  /** `null` until Rust has answered. */
  libraryAutoUpdate = $state.raw<boolean | null>(null);

  readonly #bridge: Bridge;
  /** Counts changes, so an older answer never overwrites a newer switch. */
  #libraryChanges = 0;

  constructor(bridge: Bridge) {
    super(
      () => bridge.getYtdlpAutoUpdate(),
      (enabled) => bridge.setYtdlpAutoUpdate(enabled),
    );
    this.#bridge = bridge;
  }

  override async connect(): Promise<() => void> {
    const changes = this.#libraryChanges;
    const [stop] = await Promise.all([super.connect(), this.#loadLibrary(changes)]);
    return stop;
  }

  /** `null` until Rust has answered. */
  get ytdlpAutoUpdate(): boolean | null {
    return this.value;
  }

  set ytdlpAutoUpdate(value: boolean | null) {
    this.value = value;
  }

  setYtdlpAutoUpdate(enabled: boolean): Promise<void> {
    return this.set(enabled);
  }

  async setLibraryAutoUpdate(enabled: boolean): Promise<void> {
    this.#libraryChanges += 1;
    try {
      this.libraryAutoUpdate = await this.#bridge.setAutoUpdateLibrary(enabled);
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }

  async #loadLibrary(changes: number): Promise<void> {
    try {
      const enabled = await this.#bridge.getAutoUpdateLibrary();
      if (changes === this.#libraryChanges) this.libraryAutoUpdate = enabled;
    } catch (error) {
      this.fail(error);
    }
  }
}
