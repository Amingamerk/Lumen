import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import DisconnectButton from './lib/components/DisconnectButton.svelte';
import NowPlayingView from './lib/components/NowPlayingView.svelte';
import Chip from './lib/components/ui/Chip.svelte';
import ContextMenu from './lib/components/ui/ContextMenu.svelte';
import Shelf from './lib/components/ui/Shelf.svelte';
import { shortcutFor } from './lib/shortcuts';
import { appStores, fakeBridge, playerState, queueSlice, spotifyPlayback } from './lib/testing';
import { snippet } from './lib/testing/snippet';
import Search from './routes/Search.svelte';

function dispatchSpaceOnActive(): ReturnType<typeof shortcutFor> {
  const target = (document.activeElement as HTMLElement | null) ?? document.body;
  let result: ReturnType<typeof shortcutFor> = null;
  const listener = (event: KeyboardEvent) => {
    result = shortcutFor(event);
  };
  window.addEventListener('keydown', listener, { once: true });
  target.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', code: 'Space', bubbles: true }));
  return result;
}

describe('a11y & focus stress', () => {
  it('keeps Spacebar togglePlay working after clicking Chip (radio & button), Shelf More, and DisconnectButton', async () => {
    // 1. Chip in radio mode
    const radioView = render(Chip, {
      props: {
        name: 'source',
        value: 'youtube',
        selected: false,
        onselect: () => {},
        children: snippet('<span>YouTube Music</span>'),
      },
    });
    const radio = screen.getByRole('radio', { name: 'YouTube Music' });
    await fireEvent.pointerDown(radio.parentElement ?? radio);
    await fireEvent.click(radio, { detail: 1 });
    expect(dispatchSpaceOnActive()).toEqual({ action: 'toggle' });
    radioView.unmount();

    // 2. Chip in button mode
    const btnChipView = render(Chip, {
      props: {
        selected: false,
        onselect: () => {},
        children: snippet('<span>Playlists</span>'),
      },
    });
    const btnChip = screen.getByRole('button', { name: 'Playlists' });
    await fireEvent.click(btnChip, { detail: 1 });
    expect(dispatchSpaceOnActive()).toEqual({ action: 'toggle' });
    btnChipView.unmount();

    // 3. Shelf "More" / "Show all" button
    const onall = vi.fn();
    const shelfView = render(Shelf, {
      props: {
        title: 'Liked songs',
        allLabel: 'More',
        onall,
        children: snippet('<li>Item</li>'),
      },
    });
    const moreBtn = screen.getByRole('button', { name: /More/i });
    await fireEvent.click(moreBtn, { detail: 1 });
    expect(onall).toHaveBeenCalledOnce();
    expect(dispatchSpaceOnActive()).toEqual({ action: 'toggle' });
    shelfView.unmount();

    // 4. DisconnectButton -> Cancel by mouse
    const discView = render(DisconnectButton, {
      props: { ondisconnect: () => {} },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }), { detail: 1 });
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }), { detail: 1 });
    expect(dispatchSpaceOnActive()).toEqual({ action: 'toggle' });
    discView.unmount();
  });

  it('keeps Spacebar togglePlay working after clicking Library sort button in App', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ status: 'playing' });
    const view = render(App, { props: appStores(bridge) });

    await bridge.navigate({ view: 'library' });
    const sortBtn = await screen.findByRole('button', { name: /Sort:\s*Newest first/i }, { timeout: 4000 });
    await fireEvent.click(sortBtn, { detail: 1 });
    // Close the opened sort menu via Escape or selecting an option, then verify Spacebar.
    const menuItems = await screen.findAllByRole('menuitem');
    await fireEvent.click(menuItems[1] ?? menuItems[0], { detail: 1 });

    // Blur if focus restored to sortBtn via menu close, or check space on body after pointer click.
    await fireEvent.keyDown(document.body, { key: ' ', code: 'Space' });
    expect(bridge.commands.map(([name]) => name)).toContain('togglePlay');

    view.unmount();
  });

  it('dismisses the paused Spotify notice on Search when clicking dismiss', async () => {
    const bridge = fakeBridge();
    const stores = appStores(bridge);
    const disconnect = await stores.catalog.connect();
    const view = render(Search, {
      props: {
        catalog: stores.catalog,
        library: stores.library,
        playlists: stores.playlists,
        account: 'connected',
        youtube: null,
        soundcloud: null,
        spotifyPlayback: spotifyPlayback({ connected: true, paused: { kind: 'login' } }),
        onplay: () => {},
        onqueue: () => {},
        onopen: () => {},
        onsignin: () => {},
        onresume: () => {},
        onsoundcloudlogin: () => {},
        onsoundcloudresume: () => {},
        onspotifyconnect: () => {},
        onsettings: () => {},
      },
    });

    // Switch filter to Spotify so the paused Spotify notice shows.
    const spotifyChip = screen.getByRole('radio', { name: 'Spotify' });
    await fireEvent.click(spotifyChip, { detail: 1 });

    expect(await screen.findByText('Spotify search is paused')).toBeTruthy();

    const dismissBtn = screen.getByRole('button', { name: 'Dismiss Spotify notice' });
    await fireEvent.click(dismissBtn, { detail: 1 });

    await waitFor(() => {
      expect(screen.queryByText('Spotify search is paused')).toBeNull();
    });

    view.unmount();
    disconnect();
  });

  it('navigates NowPlayingView ARIA tablist with ArrowRight, ArrowLeft, Home, and End', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ status: 'playing', upcoming: 3, queueRevision: 1 });
    bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, 3, 1);
    const playingId = bridge.snapshotState.current?.track.id ?? '';
    bridge.lyricsByTrack[playingId] = {
      trackId: playingId,
      status: 'plain',
      synced: [],
      plain: 'Words',
      source: 'LRCLIB',
    };
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;

    const view = render(NowPlayingView, {
      props: { player, queue, library, onclose: () => {} },
    });
    // Lyrics are asked for first: the tab is enabled once they are there.
    await waitFor(() =>
      expect((screen.getByRole('tab', { name: 'Lyrics' }) as HTMLButtonElement).disabled).toBe(false),
    );

    const upNextTab = screen.getByRole('tab', { name: 'Up next' });
    const relatedTab = screen.getByRole('tab', { name: 'Related' });
    const lyricsTab = screen.getByRole('tab', { name: 'Lyrics' });

    expect(upNextTab.getAttribute('aria-selected')).toBe('true');
    expect(upNextTab.getAttribute('tabindex')).toBe('0');
    expect(relatedTab.getAttribute('tabindex')).toBe('-1');
    expect(lyricsTab.getAttribute('tabindex')).toBe('-1');

    upNextTab.focus();
    await fireEvent.keyDown(upNextTab, { key: 'ArrowRight' });
    expect(relatedTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(relatedTab);
    expect(screen.getByRole('tabpanel').getAttribute('aria-labelledby')).toBe(relatedTab.id);

    await fireEvent.keyDown(relatedTab, { key: 'ArrowLeft' });
    expect(upNextTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(upNextTab);

    await fireEvent.keyDown(upNextTab, { key: 'End' });
    expect(lyricsTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(lyricsTab);

    await fireEvent.keyDown(lyricsTab, { key: 'Home' });
    expect(upNextTab.getAttribute('aria-selected')).toBe('true');

    view.unmount();
  });

  it('repositions ContextMenu when coordinates update while mounted', async () => {
    Object.defineProperty(window, 'innerWidth', { value: 1200, configurable: true });
    Object.defineProperty(window, 'innerHeight', { value: 800, configurable: true });

    const view = render(ContextMenu, {
      props: {
        x: 100,
        y: 120,
        label: 'Track actions',
        items: [{ label: 'Play next', onselect: () => {} }],
        onclose: () => {},
      },
    });

    const menu = screen.getByRole('menu', { name: 'Track actions' });
    expect(menu.style.left).toBe('100px');
    expect(menu.style.top).toBe('120px');

    // Reopen at new coordinates while still mounted (e.g., Shift+F10 on another row).
    await view.rerender({
      x: 420,
      y: 310,
      label: 'Track actions 2',
      items: [{ label: 'Add to queue', onselect: () => {} }],
      onclose: () => {},
    });

    expect(menu.style.left).toBe('420px');
    expect(menu.style.top).toBe('310px');
    expect(document.activeElement).toBe(screen.getByRole('menuitem', { name: 'Add to queue' }));

    view.unmount();
  });
});
