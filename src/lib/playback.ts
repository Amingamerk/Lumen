// Whether the Spotify playback account is connected, as Rust says, handed down to
// whatever draws a song's row.
import { getContext, setContext } from 'svelte';

const KEY = Symbol('spotify playback');

export function providePlayback(connected: () => boolean): void {
  setContext(KEY, connected);
}

/** Not connected where nothing provides it. */
export function usePlayback(): () => boolean {
  return getContext<(() => boolean) | undefined>(KEY) ?? (() => false);
}
