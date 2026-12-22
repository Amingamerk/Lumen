// The mini player through the whole app against the fake Rust side: the window
// turns into it and back as Rust says.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, fakeBridge, playerState } from './lib/testing';

async function openApp(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  bridge.snapshotState = playerState();
  const stores = appStores(bridge);
  render(App, { props: stores });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return Object.assign(bridge, { stores });
}

const miniPlayer = () => screen.queryByRole('region', { name: 'Mini player' });

describe('mini player', () => {
  it('takes the whole window while Rust has it on, and gives it back', async () => {
    const bridge = await openApp();
    expect(miniPlayer()).toBeNull();

    bridge.emitMiniPlayer(true);
    await waitFor(() => expect(miniPlayer()).toBeTruthy());
    expect(screen.queryByRole('main')).toBeNull();
    expect(screen.queryByRole('region', { name: 'Player' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Full window' }));
    await waitFor(() => expect(miniPlayer()).toBeNull());
    expect(screen.getByRole('main')).toBeTruthy();
    expect(bridge.commands).toContainEqual(['setMiniPlayer', false]);
  });

  it('keeps the player shortcuts and drops the page ones', async () => {
    const bridge = await openApp();
    bridge.emitMiniPlayer(true);
    await waitFor(() => expect(miniPlayer()).toBeTruthy());

    await fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    await fireEvent.keyDown(window, { key: 'f', ctrlKey: true });
    await fireEvent.keyDown(window, { key: 'ArrowLeft', altKey: true });

    expect(bridge.commands).toEqual([['togglePlay']]);
    expect(miniPlayer()).toBeTruthy();
  });

  it('still shows a notice, such as a skipped song', async () => {
    const bridge = await openApp();
    bridge.emitMiniPlayer(true);
    await waitFor(() => expect(miniPlayer()).toBeTruthy());

    bridge.stores.player.notice = { message: 'Skipped a song with no match', from: 'playback' };

    expect((await screen.findByRole('alert')).textContent).toContain('Skipped a song with no match');
    expect(miniPlayer()).toBeTruthy();
  });
});
