// The UI preview: the whole app in a normal browser, on made-up songs, with no
// Rust behind it. Started by `pnpm preview:ui`; a normal build never loads it.
import { mount } from 'svelte';
import App from '../App.svelte';
import { LogsStore } from '../lib/stores/logs.svelte';
import { appStores } from '../lib/testing/stores';
import { previewBridge } from './bridge';

/** Marks the page, so a build can be checked for preview code. */
export const PREVIEW_MARK = 'lumen-ui-preview';

export function mountPreview(target: HTMLElement) {
  document.documentElement.dataset.preview = PREVIEW_MARK;
  document.title = 'Lumen (UI preview, sample data)';
  const bridge = previewBridge();
  return mount(App, { target, props: { ...appStores(bridge), logs: new LogsStore(bridge) } });
}
