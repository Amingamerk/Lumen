import { setFailure } from '../errors';
import type { AboutInfo, Bridge } from '../ipc';

/** How long the "Copied" note stays. */
const COPIED_MS = 2000;

/** Local versions and the bundled licences folder shown in Settings -> About. */
export class AboutStore {
  info = $state.raw<AboutInfo | null>(null);
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);
  /** True for a moment after the diagnostics went to the clipboard. */
  copied = $state.raw(false);
  #copiedTimer: ReturnType<typeof setTimeout> | undefined;

  readonly #bridge: Bridge;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  async connect(): Promise<void> {
    try {
      this.info = await this.#bridge.getAboutInfo();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  async copyDiagnostics(): Promise<void> {
    clearTimeout(this.#copiedTimer);
    this.copied = false;
    try {
      await navigator.clipboard.writeText(await this.#bridge.getDiagnostics());
      this.error = null;
      this.copied = true;
      // A click made while this one waited may have set a timer since.
      clearTimeout(this.#copiedTimer);
      this.#copiedTimer = setTimeout(() => (this.copied = false), COPIED_MS);
    } catch (error) {
      setFailure(this, error);
    }
  }

  async openLicensesFolder(): Promise<void> {
    try {
      await this.#bridge.openLicensesFolder();
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }

  /** Clears pending UI timers when Settings unmounts. */
  dispose(): void {
    clearTimeout(this.#copiedTimer);
    this.#copiedTimer = undefined;
  }
}
