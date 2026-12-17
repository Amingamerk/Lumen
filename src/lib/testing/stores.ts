// App stores factory helper
import type { Bridge } from '../ipc';
import { createAppStores } from '../stores/registry.svelte';

/** Every store the app takes, mirroring the same fake. */
export function appStores(bridge: Bridge) {
  return createAppStores(bridge);
}
