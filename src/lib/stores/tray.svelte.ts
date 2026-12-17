import type { Bridge } from '../ipc';
import { BooleanSettingStore } from './base.svelte';

/** Whether closing the window keeps Lumen playing in the tray. */
export class TrayStore extends BooleanSettingStore {
  constructor(bridge: Bridge) {
    super(
      () => bridge.getCloseToTray(),
      (enabled) => bridge.setCloseToTray(enabled),
    );
  }

  /** `null` until Rust has answered. */
  get closeToTray(): boolean | null {
    return this.value;
  }

  set closeToTray(value: boolean | null) {
    this.value = value;
  }

  setCloseToTray(enabled: boolean): Promise<void> {
    return this.set(enabled);
  }
}
