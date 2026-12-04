import { headerTint } from '../art';

/**
 * The colour a page head is tinted with, taken from its cover. It is asked for
 * once per cover, when the cover's picture has loaded: before that Rust has no
 * thumbnail to take it from. Without one the head keeps its placeholder tone.
 */
export class HeaderTint {
  /** The tint and the cover it belongs to. */
  #tint = $state.raw<{ trackId: string; glow: string; ground: string } | null>(null);
  /** The last cover asked about, so a picture loading again asks nothing. */
  #asked: string | null = null;
  readonly #ask: (trackId: string) => Promise<string | null>;

  constructor(ask: (trackId: string) => Promise<string | null>) {
    this.#ask = ask;
  }

  /** The tint for the cover on show, if its colour is known. */
  of(trackId: string | null): { glow: string; ground: string } | null {
    return trackId && this.#tint?.trackId === trackId ? this.#tint : null;
  }

  /** Call when the picture of a cover has loaded. */
  async pictureLoaded(trackId: string): Promise<void> {
    if (this.#asked === trackId) return;
    this.#asked = trackId;
    const color = await this.#ask(trackId);
    // A newer cover was asked about meanwhile.
    if (this.#asked !== trackId) return;
    const tint = color ? headerTint(color) : null;
    this.#tint = tint ? { trackId, ...tint } : null;
  }
}
