// The shell through the whole app against the fake Rust side: the top bar's
// history and search field, and the resizable panels.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import { tauriBridge } from './lib/ipc';
import { appStores, fakeBridge, playerState, showSearch, titled } from './lib/testing';

async function openApp(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  const view = render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return { ...view, bridge };
}

const main = () => within(screen.getByRole('main'));
const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const title = () => main().queryByRole('heading', { level: 1 })?.textContent?.trim();
const shows = (name: string) => waitFor(() => expect(title()).toMatch(titled(name)));
const topbar = () => within(screen.getByRole('banner'));
const box = () => topbar().getByRole<HTMLInputElement>('searchbox');
const type = (value: string) => fireEvent.input(box(), { target: { value } });
const button = (name: string) => screen.getByRole('button', { name });
const off = (name: string) => button(name).getAttribute('aria-disabled') === 'true';
const go = (name: 'Home' | 'Search' | 'Library') =>
  name === 'Search' ? showSearch() : fireEvent.click(sidebar().getByRole('link', { name }));

describe('top bar', () => {
  it('belongs to the window, not to a page, and is the very same bar on every page', async () => {
    const { container } = await openApp();
    const bar = topbar().getByRole('search').closest('.topbar-row') as HTMLElement;
    const field = box();
    expect(screen.getByRole('main').contains(bar)).toBe(false);
    expect(container.querySelector('.shell > .shell-top')?.contains(bar)).toBe(true);

    for (const page of ['Home', 'Library', 'Search'] as const) {
      await go(page);
      await shows(page);
      expect(box()).toBe(field);
      expect(bar.isConnected).toBe(true);
      expect(topbar().getByRole('button', { name: 'Go back' })).toBeTruthy();
      expect(topbar().getByRole('button', { name: 'Settings' })).toBeTruthy();
    }
  });

  it('keeps its place with the Queue open and shut', async () => {
    const { bridge, container } = await openApp();
    const bar = () => container.querySelector('.shell > .shell-top') as HTMLElement;
    const before = bar();

    bridge.emit({
      route: { view: 'home' },
      queueOpen: true,
      canGoBack: false,
      canGoForward: false,
      entry: 0,
      revision: 1,
    });
    await screen.findByRole('complementary', { name: 'Queue' });

    expect(bar()).toBe(before);
    expect(before.contains(box())).toBe(true);
  });

  it('shows the shortcut in an empty field, and a clear button once it holds something', async () => {
    await openApp();
    const hint = () => topbar().queryByText('Ctrl F');
    expect(hint()).toBeTruthy();
    expect(topbar().queryByRole('button', { name: 'Clear search' })).toBeNull();

    await type('har');
    await shows('Search');
    expect(hint()).toBeNull();

    await fireEvent.click(topbar().getByRole('button', { name: 'Clear search' }));
    expect(box().value).toBe('');
    expect(document.activeElement).toBe(box());
    expect(hint()).toBeTruthy();
  });

  it('walks back and forward through the pages that were shown', async () => {
    const { bridge } = await openApp();
    expect([off('Go back'), off('Go forward')]).toEqual([true, true]);

    await go('Library');
    await fireEvent.click(button('Settings'));
    await shows('Settings');
    expect([off('Go back'), off('Go forward')]).toEqual([false, true]);

    await fireEvent.click(button('Go back'));
    await shows('Library');
    expect(off('Go forward')).toBe(false);
    await fireEvent.click(button('Go back'));
    await shows('Home');
    expect(off('Go back')).toBe(true);
    await fireEvent.click(button('Go forward'));
    await shows('Library');

    expect(bridge.commands).toEqual([['goBack'], ['goBack'], ['goForward']]);
  });

  it('marks the gear while Settings is open', async () => {
    await openApp();
    expect(button('Settings').getAttribute('aria-current')).toBeNull();

    await fireEvent.click(button('Settings'));
    await shows('Settings');

    expect(button('Settings').getAttribute('aria-current')).toBe('page');
  });

  it('opens Search when something is typed on another page, and keeps the typing', async () => {
    const { bridge } = await openApp();
    await go('Library');
    await shows('Library');
    const field = box();
    field.focus();

    await type('har');
    await shows('Search');

    // The same field, still holding the keyboard and what was typed.
    expect(box()).toBe(field);
    expect(document.activeElement).toBe(field);
    expect(field.value).toBe('har');
    expect(bridge.searches).toEqual([]);

    await fireEvent.submit(topbar().getByRole('search'));
    await waitFor(() => expect(bridge.searches).toEqual([{ query: 'har', filter: 'all' }]));
  });

  it('submits under the chip Rust remembers, even before Search has loaded', async () => {
    const bridge = fakeBridge();
    bridge.remembered = { query: 'lamp', filter: 'youtube', kind: 'all' };
    await openApp(bridge);

    await type('har');
    await fireEvent.submit(topbar().getByRole('search'));

    await waitFor(() => expect(bridge.searches).toEqual([{ query: 'har', filter: 'youtube' }]));
  });

  it('only opens Search on Enter in an empty field elsewhere', async () => {
    const { bridge } = await openApp();

    await fireEvent.submit(topbar().getByRole('search'));
    await shows('Search');

    expect(bridge.searches).toEqual([]);
  });

  it('empties the field away from Search, and shows the last query on return', async () => {
    const bridge = fakeBridge();
    bridge.remembered = { query: 'lamp', filter: 'all', kind: 'all' };
    await openApp(bridge);
    await go('Search');
    await waitFor(() => expect(box().value).toBe('lamp'));
    await type('half typ');

    await go('Home');
    await shows('Home');
    expect(box().value).toBe('');

    await go('Search');
    await waitFor(() => expect(box().value).toBe('lamp'));
  });

  it('washes the page in the tint of a playlist header, leaves the top bar alone, and drops the wash on a plain page', async () => {
    const { container } = await openApp();
    const wash = () => container.querySelector('.page-wash');
    expect(wash()).toBeNull();

    await fireEvent.click(sidebar().getByRole('link', { name: 'Night shift, playlist' }));
    await shows('Night shift');
    await waitFor(() => expect(wash()?.getAttribute('data-tone')).not.toBeNull());
    expect(wash()?.getAttribute('data-tone')).toBe(
      container.querySelector('.hero')?.getAttribute('data-tone'),
    );
    // The window's chrome keeps its own colour, whatever the page wears.
    expect(container.querySelector('.shell-top [data-tone], .shell-top[data-tone]')).toBeNull();

    await go('Home');
    await waitFor(() => expect(wash()).toBeNull());
  });
});

describe('panels', () => {
  const handle = (name: string) => screen.getByRole('separator', { name });
  const shell = (container: HTMLElement) => container.querySelector('.shell') as HTMLElement;
  const width = (container: HTMLElement, side: 'left' | 'right') =>
    shell(container).style.getPropertyValue(`--panel-${side}`);

  it('takes the widths Rust kept, asking once', async () => {
    const bridge = fakeBridge();
    bridge.panelWidths = { left: 300, right: 400 };
    const { container } = await openApp(bridge);

    await waitFor(() => expect(width(container, 'left')).toBe('300px'));
    expect(width(container, 'right')).toBe('400px');
    expect(bridge.calls.filter((call) => call === 'getPanelWidths')).toHaveLength(1);
  });

  it('resizes the library panel from the keyboard and keeps the width in Rust', async () => {
    const { bridge, container } = await openApp();

    await fireEvent.keyDown(handle('Resize the library panel'), { key: 'ArrowRight' });
    await fireEvent.keyUp(handle('Resize the library panel'), { key: 'ArrowRight' });

    expect(width(container, 'left')).toBe('280px');
    expect(bridge.savedPanelWidths).toEqual([{ left: 280, right: 320 }]);
  });

  it('has the right panel and its edge only while the Queue is open', async () => {
    const { bridge, container } = await openApp();
    expect(screen.queryByRole('separator', { name: 'Resize the right panel' })).toBeNull();
    expect(shell(container).getAttribute('data-right')).toBeNull();

    bridge.emit({
      route: { view: 'home' },
      queueOpen: true,
      canGoBack: false,
      canGoForward: false,
      entry: 0,
      revision: 1,
    });

    await waitFor(() => expect(handle('Resize the right panel')).toBeTruthy());
    expect(shell(container).getAttribute('data-right')).toBe('open');
    expect(await screen.findByRole('complementary', { name: 'Queue' })).toBeTruthy();
  });
});

describe('Settings toggle', () => {
  it('goes back to the page before when Settings is pressed again', async () => {
    const { bridge } = await openApp();
    await go('Library');
    await shows('Library');

    await fireEvent.click(button('Settings'));
    await shows('Settings');
    await fireEvent.click(button('Settings'));

    await shows('Library');
    expect(bridge.commands.at(-1)).toEqual(['goBack']);
  });
});

describe('Now Playing in the shell', () => {
  afterEach(() => vi.restoreAllMocks());

  async function openPlaying() {
    const { bridge } = await openApp();
    bridge.emitPlayer(playerState());
    const bar = within(screen.getByRole('region', { name: 'Player' }));
    await fireEvent.click(await bar.findByRole('button', { name: 'Now playing view' }));
    return { bridge, view: await screen.findByRole('dialog', { name: 'Now playing view' }) };
  }

  it('shows inside the stage, between the top bar and the player bar', async () => {
    const { view } = await openPlaying();

    expect(screen.getByRole('main').contains(view)).toBe(true);
    expect(screen.getByRole('region', { name: 'Player' })).toBeTruthy();
    expect(box()).toBeTruthy();
  });

  it('keeps the sidebar by default, and tucks it away and back from the top-left button', async () => {
    await openPlaying();
    const shell = document.querySelector('.shell') as HTMLElement;
    expect(shell.dataset.left).toBeUndefined();
    expect(sidebar().getByRole('link', { name: 'Library' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Tuck the sidebar away' }));
    expect(shell.dataset.left).toBe('hidden');

    await fireEvent.click(screen.getByRole('button', { name: 'Pull out the sidebar' }));
    expect(shell.dataset.left).toBeUndefined();
  });

  it('follows a window that is already fullscreen when the page loads', async () => {
    // The window calls go to Rust, not to the fake bridge.
    const asked = vi.spyOn(tauriBridge, 'isWindowFullscreen').mockResolvedValue(true);
    vi.spyOn(tauriBridge, 'onWindowFullscreenChanged').mockResolvedValue(() => {});
    const { bridge } = await openApp();
    bridge.emitPlayer(playerState());
    const bar = within(screen.getByRole('region', { name: 'Player' }));
    await fireEvent.click(await bar.findByRole('button', { name: 'Now playing view' }));
    const view = await screen.findByRole('dialog', { name: 'Now playing view' });

    await waitFor(() => expect(view.hasAttribute('data-fullscreen')).toBe(true));
    expect(asked).toHaveBeenCalled();
  });

  it('closes when a sidebar destination is chosen, and leaves normal pages alone', async () => {
    await openPlaying();

    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Now playing view' })).toBeNull());
    await shows('Library');
    expect((document.querySelector('.shell') as HTMLElement).dataset.left).toBeUndefined();
  });

  it('closes when the top bar goes elsewhere', async () => {
    await openPlaying();

    await fireEvent.click(button('Settings'));

    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Now playing view' })).toBeNull());
    await shows('Settings');
  });
});
