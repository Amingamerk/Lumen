import { describe, expect, it } from 'vitest';
import type { PanelWidths } from '../ipc';
import { fakeBridge } from '../testing';
import { PanelsStore } from './panels.svelte';

describe('PanelsStore', () => {
  it('starts at the default widths and takes the ones Rust kept', async () => {
    const bridge = fakeBridge();
    bridge.panelWidths = { left: 300, right: 400 };
    const store = new PanelsStore(bridge);
    expect(store.widths).toEqual({ left: 264, right: 320 });

    await store.connect();

    expect(store.widths).toEqual({ left: 300, right: 400 });
  });

  it('shows a drag at once, held in range, and tells Rust only on commit', async () => {
    const bridge = fakeBridge();
    const store = new PanelsStore(bridge);

    store.resize('left', 10_000);
    store.resize('right', 301.6);

    expect(store.widths).toEqual({ left: 420, right: 302 });
    expect(bridge.savedPanelWidths).toEqual([]);
    await store.commit();
    expect(bridge.savedPanelWidths).toEqual([{ left: 420, right: 302 }]);
  });

  it('does not let an older answer undo a newer drag', async () => {
    const bridge = fakeBridge();
    let answer: (widths: PanelWidths) => void = () => {};
    bridge.getPanelWidths = () => new Promise<PanelWidths>((resolve) => (answer = resolve));
    const store = new PanelsStore(bridge);
    const connected = store.connect();

    store.resize('left', 350);
    answer({ left: 220, right: 320 });
    await connected;

    expect(store.widths.left).toBe(350);
  });

  it('keeps the widths shown and says why when Rust cannot keep them', async () => {
    const bridge = fakeBridge();
    bridge.failPanelWidths = 'the library is unavailable';
    const store = new PanelsStore(bridge);

    store.resize('left', 350);
    await store.commit();

    expect(store.widths.left).toBe(350);
    expect(store.error).toContain('the library is unavailable');
  });

  it('takes the folded library panel Rust kept, and tells Rust of a toggle', async () => {
    const bridge = fakeBridge();
    bridge.sidebarCollapsed = true;
    const store = new PanelsStore(bridge);
    expect(store.collapsed).toBe(false);

    await store.connect();
    expect(store.collapsed).toBe(true);

    await store.toggleCollapsed();
    expect(store.collapsed).toBe(false);
    expect(bridge.sidebarCollapsed).toBe(false);
  });
});
