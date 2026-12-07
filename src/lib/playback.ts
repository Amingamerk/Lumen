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

const OFF_KEY = Symbol('spotify web playback off');

/** Whether the user has turned web playback off, as Rust says. */
export function provideSwitchedOff(off: () => boolean): void {
  setContext(OFF_KEY, off);
}

/** Not off where nothing provides it. */
export function useSwitchedOff(): () => boolean {
  return getContext<(() => boolean) | undefined>(OFF_KEY) ?? (() => false);
}
