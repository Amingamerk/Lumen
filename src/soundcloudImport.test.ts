// The SoundCloud import, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { SoundcloudImport, TrackRow } from './lib/ipc';
import { appStores, fakeBridge, soundcloudImport, soundcloudStatus, tracks } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const button = (name: string | RegExp) => main().getByRole('button', { name });
const noButton = (name: string | RegExp) => main().queryByRole('button', { name });

const liked = (title: string, id: string): TrackRow => ({
  ...tracks()[0],
  id,
  title,
  sources: [{ source: 'soundcloud', badge: 'SC' }],
});

async function openImport(bridge = fakeBridge(), account: 'connected' | 'disconnected' = 'connected') {
  bridge.soundcloud = soundcloudStatus({ account });
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSoundcloudImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await fireEvent.click(await main().findByRole('button', { name: 'SoundCloud' }));
  // The imported songs are listed under the Liked songs chip.
  await fireEvent.click(main().getByRole('radio', { name: 'Liked songs' }));
  return bridge;
}

function withState(change: Partial<SoundcloudImport> & Pick<SoundcloudImport, 'state'>) {
  const bridge = fakeBridge();
  bridge.soundcloudImported = soundcloudImport(change);
  return bridge;
}

describe('the SoundCloud import', () => {
  it('offers the import and asks Rust for it', async () => {
    const bridge = await openImport();

    await fireEvent.click(button('Import from SoundCloud'));

    expect(bridge.commands).toEqual([['importFromSoundcloud']]);
    expect(main().getByText('Nothing imported yet')).toBeTruthy();
  });

  it('sends the user to Settings to log in, not to the sidebar', async () => {
    const bridge = await openImport(fakeBridge(), 'disconnected');

    expect(await main().findByText(/SoundCloud is not connected/)).toBeTruthy();
    expect(screen.getByRole('main').textContent).not.toContain('sidebar');
    await fireEvent.click(button('Open Settings'));

    expect(bridge.requested.at(-1)).toEqual({ view: 'settings' });
    expect(await main().findByRole('region', { name: 'Accounts' })).toBeTruthy();
  });

  it('shows the progress and the liked songs as they arrive, and plays them', async () => {
    const bridge = await openImport();

    bridge.soundcloudSongs = [liked('Harbor Lights', 's1')];
    bridge.emitSoundcloudImport(
      soundcloudImport({ revision: 1, state: 'importing', imported: 1, read: 1 }),
    );

    expect(await main().findByText('Importing your likes: 1 read')).toBeTruthy();
    expect(await main().findByText('Harbor Lights')).toBeTruthy();
    expect(noButton('Import from SoundCloud')).toBeNull();

    bridge.soundcloudSongs = [...bridge.soundcloudSongs, liked('Lamplighter', 's2')];
    bridge.emitSoundcloudImport(
      soundcloudImport({ revision: 2, state: 'done', imported: 2, read: 2 }),
    );

    expect(await main().findByText('Lamplighter')).toBeTruthy();
    expect(main().getByText('Import finished')).toBeTruthy();

    await fireEvent.click(button('Play Lamplighter by ' + tracks()[0].artists.join(', ')));
    expect(bridge.commands).toContainEqual(['playList', { kind: 'soundcloud' }, 1, 's2']);
  });

  it.each([
    ['preview', 'Preview only'],
    ['blocked', 'Not available here'],
    ['refused', 'Cannot be played'],
    ['gone', 'No longer on SoundCloud'],
  ] as const)('greys out a %s song, says why and does not play it', async (why, words) => {
    const bridge = withState({ state: 'done', imported: 2 });
    bridge.soundcloudSongs = [
      { ...liked('Harbor Lights', 's1'), unplayable: why },
      liked('Lamplighter', 's2'),
    ];
    await openImport(bridge);

    const title = await main().findByText('Harbor Lights');
    const row = within(title.closest('[role="row"]') as HTMLElement);

    expect(row.getByText(words)).toBeTruthy();
    expect(title.closest('[data-unplayable]')).toBeTruthy();
    expect(row.queryByRole('button', { name: /^Play |queue|next/i })).toBeNull();
    // It can still be taken elsewhere, such as out of the likes.
    expect(row.getByRole('button', { name: 'Add Harbor Lights to a playlist' })).toBeTruthy();
    const playable = main().getByText('Lamplighter').closest('[role="row"]') as HTMLElement;
    expect(playable.hasAttribute('data-unplayable')).toBe(false);
    expect(within(playable).getByRole('button', { name: /^Play Lamplighter/ })).toBeTruthy();
  });

  it('says how far the playlists have come', async () => {
    await openImport(
      withState({
        revision: 1,
        state: 'importing',
        read: 2,
        playlists: { done: 1, total: 3 },
      }),
    );

    expect(await main().findByText('Importing playlists: 1 of 3')).toBeTruthy();
  });

  it.each([
    [{ state: 'paused' } as const, /was not finished/, 'Resume import'],
    [
      { state: 'stopped', message: 'SoundCloud asked Lumen to slow down' } as const,
      /stopped: SoundCloud asked Lumen to slow down/,
      'Try again',
    ],
  ])('offers to go on when it is %o', async (change, text, label) => {
    const bridge = await openImport(withState(change));

    expect(await main().findByText(text)).toBeTruthy();
    await fireEvent.click(button(label));
    await fireEvent.click(button('Cancel import'));

    expect(bridge.commands).toEqual([['importFromSoundcloud'], ['cancelSoundcloudImport']]);
  });

  it('marks an imported playlist and lets it be renamed or hidden, not deleted', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'soundcloud';
    render(App, { props: appStores(bridge) });

    const link = await sidebar().findByRole('link', {
      name: 'Night shift, playlist from SoundCloud',
    });
    expect(link.textContent).toContain('Playlist · SoundCloud');
    await fireEvent.click(link);

    expect(await main().findByText('Playlist from SoundCloud')).toBeTruthy();
    await fireEvent.click(button(/^More options for/));
    for (const name of ['Rename', 'Hide playlist']) {
      expect(main().getByRole('menuitem', { name })).toBeTruthy();
    }
    expect(main().queryByRole('menuitem', { name: 'Delete playlist' })).toBeNull();
  });

  it('says why when Rust has no import', async () => {
    const bridge = fakeBridge();
    bridge.failSoundcloudImport = 'there is no library to import into';

    await openImport(bridge);

    expect((await main().findByRole('alert')).textContent).toContain('no library');
  });
});
