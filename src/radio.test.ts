// Start radio on song rows and the player bar, driven through the whole app
// against the fake Rust side.
import { invoke } from '@tauri-apps/api/core';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import { tauriBridge } from './lib/ipc';
import { appStores, fakeBridge, playerState, queueSlice, tracks, showSearch } from './lib/testing';

vi.mock('@tauri-apps/api/core', async (original) => ({
  ...(await original<typeof import('@tauri-apps/api/core')>()),
  invoke: vi.fn(async () => null),
}));

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const bar = () => within(screen.getByRole('region', { name: 'Player' }));
const radio = (title: string) => `Start radio from ${title}`;
const started = (bridge: ReturnType<typeof fakeBridge>) =>
  bridge.commands.filter(([name]) => name === 'startRadio');

async function openApp(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: /^night shift, playlist$/i });
  await waitFor(() => expect(bridge.calls).toContain('getLibrarySummary'));
  return bridge;
}

async function go(name: 'Search' | 'Library') {
  await (name === 'Search' ? showSearch() : fireEvent.click(sidebar().getByRole('link', { name })));
  await waitFor(() => expect(screen.getByRole('heading', { level: 1 }).textContent).toBe(name));
}

async function openLiked() {
  await go('Library');
  await screen.findByRole('region', { name: 'Playlists' });
  await fireEvent.click(main().getByRole('radio', { name: 'Liked songs' }));
}

describe('start radio', () => {
  it('starts from a search result without playing it as a result', async () => {
    const bridge = await openApp();
    await go('Search');
    await screen.findByRole('region', { name: 'Songs' });

    await fireEvent.click(main().getByRole('button', { name: radio('Harbor Lights') }));

    expect(bridge.commands).toEqual([['startRadio', 't1']]);
  });

  it('starts from a library song', async () => {
    const bridge = fakeBridge();
    bridge.likedIds = ['t2'];
    bridge.rowsById.set('t2', tracks()[1]);
    await openApp(bridge);
    await openLiked();

    await fireEvent.click(await main().findByRole('button', { name: radio('Lamplighter') }));

    expect(bridge.commands).toEqual([['startRadio', 't2']]);
  });

  it('is not offered on a song that cannot be played', async () => {
    const bridge = fakeBridge();
    bridge.likedIds = ['t1', 't2'];
    bridge.rowsById.set('t1', { ...tracks()[0], unplayable: 'preview' });
    bridge.rowsById.set('t2', tracks()[1]);
    await openApp(bridge);
    await openLiked();
    await main().findByRole('button', { name: radio('Lamplighter') });

    expect(main().queryByRole('button', { name: radio('Harbor Lights') })).toBeNull();
  });

  it('starts from the song in the player bar', async () => {
    const bridge = await openApp();
    expect(bar().queryByRole('button', { name: /^Start radio/ })).toBeNull();
    bridge.emitPlayer(playerState());

    await fireEvent.click(await bar().findByRole('button', { name: radio('Harbor Lights') }));

    expect(bridge.commands).toEqual([['startRadio', 't1']]);
  });

  it('is not offered in the player bar for a local file', async () => {
    const bridge = await openApp();
    const file = { ...tracks()[0], title: 'A file', sources: [] };

    bridge.emitPlayer(playerState({ current: { key: 1, track: file, autoplay: false, alone: false } }));
    await bar().findByText('A file');

    expect(bar().queryByRole('button', { name: /^Start radio/ })).toBeNull();
  });

  it('starts from an upcoming song of the queue', async () => {
    const bridge = fakeBridge();
    bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, 2);
    await openApp(bridge);
    bridge.emitPlayer(playerState({ upcoming: 2 }));
    bridge.emit({ route: { view: 'home' }, queueOpen: true, canGoBack: false, canGoForward: false, entry: 0, revision: 1 });
    const panel = within(await screen.findByRole('complementary', { name: 'Queue' }));

    await fireEvent.click(await panel.findByRole('button', { name: radio('Track 2') }));

    expect(started(bridge)).toEqual([['startRadio', 'n2']]);
  });

  it('shows what Rust says of the radio', async () => {
    const bridge = await openApp();
    bridge.radioNotice = 'These songs come from your own history.';
    bridge.emitPlayer(playerState());

    await fireEvent.click(await bar().findByRole('button', { name: radio('Harbor Lights') }));

    expect(await screen.findByText('These songs come from your own history.')).toBeTruthy();
  });

  it('calls the Rust command and nothing else', async () => {
    await tauriBridge.startRadio('t1');

    expect(vi.mocked(invoke).mock.calls).toEqual([['start_radio', { trackId: 't1' }]]);
  });
});
