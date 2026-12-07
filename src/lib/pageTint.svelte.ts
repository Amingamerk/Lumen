// The colour of a page's header, which the top bar takes on as the page scrolls.
// The main frame provides it; a page with a tinted header says what it is.
import { getContext, setContext } from 'svelte';

export interface PageTint {
  /** The placeholder tone of app.css, used until the cover's colour is known. */
  tone: number;
  glow?: string;
  ground?: string;
}

export class PageTintState {
  current = $state.raw<PageTint | null>(null);
}

const KEY = Symbol('page-tint');

/** Call from the component that holds the top bar and the pages. */
export function providePageTint(): PageTintState {
  const state = new PageTintState();
  setContext(KEY, state);
  return state;
}

/** Call from a page with a tinted header. Outside a main frame it does nothing. */
export function usePageTint(tint: () => PageTint | null): void {
  const state = getContext<PageTintState | undefined>(KEY);
  if (!state) return;
  $effect(() => {
    state.current = tint();
    return () => {
      state.current = null;
    };
  });
}
