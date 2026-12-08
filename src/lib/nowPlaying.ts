// The song that is current, as Rust says, handed down to whatever draws a song's row.
import { getContext, setContext } from 'svelte';

export interface CurrentSong {
  trackId: string;
  /** False while it is paused or still loading. */
  playing: boolean;
}

const KEY = Symbol('now playing');

export function provideNowPlaying(current: () => CurrentSong | null): void {
  setContext(KEY, current);
}

/** Nothing is current where nothing provides it. */
export function useNowPlaying(): () => CurrentSong | null {
  return getContext<(() => CurrentSong | null) | undefined>(KEY) ?? (() => null);
}
