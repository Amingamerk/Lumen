// Starting a radio, handed down to whatever draws a song's row.
import { getContext, setContext } from 'svelte';

type StartRadio = (trackId: string) => void;

const KEY = Symbol('start radio');

export function provideRadio(start: StartRadio): void {
  setContext(KEY, start);
}

/** `undefined` where nothing provides it: rows then have no radio button. */
export function useRadio(): StartRadio | undefined {
  return getContext<StartRadio | undefined>(KEY);
}
