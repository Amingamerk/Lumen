import { createRawSnippet } from 'svelte';

/** A snippet of fixed markup, for components that take one. `html` has one root element. */
export function snippet(html: string) {
  return createRawSnippet(() => ({ render: () => html }));
}
