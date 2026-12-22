// The keyboard, through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, fakeBridge, playerState, showSearch, titled } from './lib/testing';

async function openApp(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  bridge.remembered = { query: '', filter: 'all', kind: 'all' };
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: /^night shift, playlist$/i });
  await waitFor(() => expect(bridge.calls).toContain('getPlayerState'));
  return bridge;
}

const main = () => within(screen.getByRole('main'));
const searchbox = () =>
  within(screen.getByRole('banner')).getByRole<HTMLInputElement>('searchbox');
const row = () =>
  main().findByRole('button', { name: 'Play Harbor Lights by Mira Sol, Juno Park' });

/** Whether the press was kept from the page. */
async function press(key: string, init: KeyboardEventInit = {}) {
  const target = document.activeElement ?? document.body;
  return !(await fireEvent.keyDown(target, { key, ...init }));
}

describe('keyboard shortcuts', () => {
  it('toggles play with Space', async () => {
    const bridge = await openApp();
    bridge.emitPlayer(playerState());

    expect(await press(' ')).toBe(true);
    expect(await press(' ', { repeat: true })).toBe(true);

    expect(bridge.commands).toEqual([['togglePlay']]);
  });

  it('pauses with Space after a row was clicked', async () => {
    const bridge = await openApp();
    await showSearch();
    const play = await row();

    play.focus();
    await fireEvent.click(play, { detail: 1 });
    expect(document.activeElement).toBe(document.body);
    await press(' ');

    expect(bridge.commands).toEqual([['playSearchResult', 't1'], ['togglePlay']]);
  });

  it('keeps the focus on a row activated from the keyboard', async () => {
    const bridge = await openApp();
    await showSearch();
    const play = await row();

    play.focus();
    await fireEvent.click(play, { detail: 0 });
    expect(document.activeElement).toBe(play);
    expect(await press(' ')).toBe(false);

    expect(bridge.commands).toEqual([['playSearchResult', 't1']]);
  });

  it('lets a space be typed in the search box', async () => {
    const bridge = await openApp();
    await showSearch();
    await waitFor(() => expect(searchbox()).toBeTruthy());

    searchbox().focus();

    expect(await press(' ')).toBe(false);
    expect(bridge.commands).toEqual([]);
  });

  it('opens Search and focuses the box with Ctrl+F', async () => {
    const bridge = await openApp();

    expect(await press('f', { ctrlKey: true })).toBe(true);

    expect(bridge.requested).toEqual([{ view: 'search' }]);
    await waitFor(() => expect(document.activeElement).toBe(searchbox()));
  });

  it('focuses the box with Ctrl+F when already on Search', async () => {
    await openApp();
    await showSearch();
    await waitFor(() => expect(searchbox()).toBeTruthy());
    expect(document.activeElement).not.toBe(searchbox());

    expect(await press('f', { ctrlKey: true })).toBe(true);

    await waitFor(() => expect(document.activeElement).toBe(searchbox()));
  });

  it('walks the route history with Alt and the arrows, and the mouse side buttons', async () => {
    const bridge = await openApp();

    // Nowhere to go yet: the press is kept from the page and Rust is not asked.
    expect(await press('ArrowLeft', { altKey: true })).toBe(true);
    expect(bridge.commands).toEqual([]);

    await fireEvent.click(screen.getByRole('link', { name: 'Library' }));
    await press('ArrowLeft', { altKey: true });
    await waitFor(() => expect(main().getByRole('heading', { level: 1 }).textContent).toMatch(titled('Home')));
    await press('ArrowRight', { altKey: true });
    await waitFor(() =>
      expect(main().getByRole('heading', { level: 1 }).textContent).toBe('Library'),
    );
    await fireEvent.mouseUp(document.body, { button: 3 });
    await waitFor(() => expect(main().getByRole('heading', { level: 1 }).textContent).toMatch(titled('Home')));
    await fireEvent.mouseUp(document.body, { button: 4 });

    expect(bridge.commands).toEqual([['goBack'], ['goForward'], ['goBack'], ['goForward']]);
  });

  it('keeps the page behind a dialog when a mouse side button is pressed', async () => {
    const bridge = await openApp();
    await fireEvent.click(screen.getByRole('link', { name: 'Library' }));
    const dialog = document.createElement('div');
    dialog.setAttribute('aria-modal', 'true');
    document.body.append(dialog);
    try {
      await fireEvent.mouseUp(document.body, { button: 3 });
      expect(bridge.commands).toEqual([]);
      expect((await main().findByRole('heading', { level: 1 })).textContent).toBe('Library');
    } finally {
      dialog.remove();
    }
  });

  it('skips, seeks and changes the volume', async () => {
    const bridge = await openApp();

    await press('ArrowLeft', { ctrlKey: true });
    await press('ArrowRight', { ctrlKey: true });
    await press('ArrowRight', { shiftKey: true });
    await press('ArrowDown', { ctrlKey: true });

    expect(bridge.commands).toEqual([
      ['previousTrack'],
      ['nextTrack'],
      ['seekBy', 5000],
      ['changeVolume', -5],
    ]);
  });
});
