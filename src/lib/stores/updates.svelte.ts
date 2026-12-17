import type { Bridge } from '../ipc';
import { BooleanSettingStore } from './base.svelte';

/** Whether Rust keeps yt-dlp current. Only Rust talks to GitHub. */
export class UpdatesStore extends BooleanSettingStore {
  constructor(bridge: Bridge) {
    super(
      () => bridge.getYtdlpAutoUpdate(),
      (enabled) => bridge.setYtdlpAutoUpdate(enabled),
    );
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
}
