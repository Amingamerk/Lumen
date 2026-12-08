import { setFailure } from '../errors';
import type { Bridge, PanelWidths } from '../ipc';

/** Each side panel's range and starting width. Mirrors src-tauri/src/library/panels.rs. */
export const PANEL_LIMITS = {
  left: { min: 220, max: 420, default: 264 },
  right: { min: 280, max: 480, default: 320 },
} as const;

export type PanelSide = keyof typeof PANEL_LIMITS;

/**
 * The side panels' widths. Rust keeps them; while a panel is being dragged the
 * width shown runs ahead, until the drag ends and Rust is told.
 */
export class PanelsStore {
  widths = $state.raw<PanelWidths>({
    left: PANEL_LIMITS.left.default,
    right: PANEL_LIMITS.right.default,
  });
  /** Whether the library panel is a rail of icons. */
  collapsed = $state.raw(false);
  /** Why the last request to Rust failed, if it did. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);

  readonly #bridge: Bridge;
  /** Grows with every resize, so an older answer does not undo a newer drag. */
  #changes = 0;
  /** The same for folding the library panel. */
  #toggles = 0;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Asks Rust once for how the panels were left. There is nothing to stop. */
  async connect(): Promise<() => void> {
    await Promise.all([
      this.#ask(() => this.#bridge.getPanelWidths()),
      this.#askCollapsed(() => this.#bridge.getSidebarCollapsed()),
    ]);
    return () => {};
  }

  /** Folds the library panel into its rail, or opens it again. Rust keeps which. */
  toggleCollapsed(): Promise<void> {
    const collapsed = !this.collapsed;
    this.#toggles += 1;
    this.collapsed = collapsed;
    return this.#askCollapsed(() => this.#bridge.setSidebarCollapsed(collapsed));
  }

  /** Shows a new width, held inside the panel's range. `commit` keeps it. */
  resize(side: PanelSide, width: number): void {
    const { min, max } = PANEL_LIMITS[side];
    const held = Math.round(Math.min(max, Math.max(min, width)));
    if (held === this.widths[side]) return;
    this.#changes += 1;
    this.widths = { ...this.widths, [side]: held };
  }

  commit(): Promise<void> {
    return this.#ask(() => this.#bridge.setPanelWidths(this.widths));
  }

  async #askCollapsed(request: () => Promise<boolean>): Promise<void> {
    const asked = this.#toggles;
    try {
      const collapsed = await request();
      if (asked === this.#toggles) this.collapsed = collapsed;
    } catch (error) {
      setFailure(this, error);
    }
  }

  async #ask(request: () => Promise<PanelWidths>): Promise<void> {
    const asked = this.#changes;
    try {
      const widths = await request();
      if (asked === this.#changes) this.widths = widths;
      this.error = null;
    } catch (error) {
      setFailure(this, error);
    }
  }
}
