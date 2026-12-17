// The UI preview: the whole app in a normal browser, on made-up songs, with no
// Rust behind it. Started by `pnpm preview:ui`; a normal build never loads it.
import { mount } from 'svelte';
import App from '../App.svelte';
import { createAppStores } from '../lib/stores/registry.svelte';
import { previewBridge } from './bridge';

/** Marks the page, so a build can be checked for preview code. */
export const PREVIEW_MARK = 'lumen-ui-preview';

export function mountPreview(target: HTMLElement) {
  document.documentElement.dataset.preview = PREVIEW_MARK;
  document.title = 'Lumen (UI preview, sample data)';
  return mount(App, { target, props: createAppStores(previewBridge()) });
}
