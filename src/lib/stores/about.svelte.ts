import type { AboutInfo, Bridge } from '../ipc';
import { FailableStore } from './base.svelte';

/** How long the "Copied" note stays. */
const COPIED_MS = 2000;

/** Local versions and the bundled licences folder shown in Settings -> About. */
export class AboutStore extends FailableStore {
  info = $state.raw<AboutInfo | null>(null);
  /** True for a moment after the diagnostics went to the clipboard. */
  copied = $state.raw(false);
  #copiedTimer: ReturnType<typeof setTimeout> | undefined;

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  connect(): Promise<void> {
    return this.run(async () => {
      this.info = await this.#bridge.getAboutInfo();
    });
  }

  async copyDiagnostics(): Promise<void> {
    clearTimeout(this.#copiedTimer);
    this.copied = false;
    await this.run(async () => {
      await navigator.clipboard.writeText(await this.#bridge.getDiagnostics());
      this.copied = true;
      // A click made while this one waited may have set a timer since.
      clearTimeout(this.#copiedTimer);
      this.#copiedTimer = setTimeout(() => (this.copied = false), COPIED_MS);
    });
  }

  openLicensesFolder(): Promise<void> {
    return this.run(() => this.#bridge.openLicensesFolder());
  }

  /** Clears pending UI timers when Settings unmounts. */
  dispose(): void {
    clearTimeout(this.#copiedTimer);
    this.#copiedTimer = undefined;
  }
}
