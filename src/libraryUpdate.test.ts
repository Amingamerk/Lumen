// Updating the imports, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { changesMessage } from './lib/libraryUpdate';
import {
  appStores,
  fakeBridge,
  soundcloudImport,
  soundcloudStatus,
  spotifyImport,
  youtubeImport,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const chip = (name: string) => main().getByRole('button', { name });
const service = (name: RegExp) => main().findByRole('button', { name });

/** The Library with every service imported once. */
async function openLibrary() {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.soundcloud = soundcloudStatus({ account: 'connected' });
  bridge.youtubeImported = youtubeImport({ state: 'idle', updatable: true });
  bridge.soundcloudImported = soundcloudImport({ state: 'idle', updatable: true });
  bridge.spotify = spotifyImport({ state: 'done', updatable: true });
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await main().findByRole('button', { name: 'Update all' });
  return bridge;
}

describe('updating the imports', () => {
  it('offers no update before anything is imported', async () => {
    const bridge = fakeBridge();
    render(App, { props: appStores(bridge) });
    await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

    expect(main().queryByRole('button', { name: 'Update all' })).toBeNull();
  });

  it('asks Rust to update every imported service', async () => {
    const bridge = await openLibrary();

    await fireEvent.click(chip('Update all'));

    expect(bridge.commands).toEqual([
      ['updateFromYoutube'],
      ['updateFromSoundcloud'],
      ['updateFromSpotify'],
    ]);
  });

  it('updates one service from its own section, and imports again from the menu', async () => {
    const bridge = await openLibrary();
    await fireEvent.click(await service(/^SoundCloud$/));

    await fireEvent.click(await service(/^Update$/));
    await fireEvent.click(chip('More import actions'));
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Import again' }));

    expect(bridge.commands).toEqual([['updateFromSoundcloud'], ['importFromSoundcloud']]);
  });

  it('shows the progress of an update and cancels it', async () => {
    const bridge = await openLibrary();

    bridge.emitSoundcloudImport(
      soundcloudImport({ revision: 1, state: 'importing', update: true }),
    );
    expect(await main().findByText('SoundCloud: Checking for new songs…')).toBeTruthy();

    bridge.emitSoundcloudImport(
      soundcloudImport({
        revision: 2,
        state: 'importing',
        update: true,
        playlists: { done: 1, total: 3 },
      }),
    );
    expect(await main().findByText('SoundCloud: Updating playlists: 1 of 3')).toBeTruthy();

    await fireEvent.click(chip('Cancel SoundCloud update'));
    expect(bridge.commands).toEqual([['cancelSoundcloudImport']]);
  });

  it('says what the updates changed once all of them are over', async () => {
    const bridge = await openLibrary();

    bridge.emitYoutubeImport(youtubeImport({ revision: 1, state: 'importing', update: true }));
    bridge.emitSoundcloudImport(
      soundcloudImport({ revision: 1, state: 'importing', update: true }),
    );
    bridge.emitYoutubeImport(
      youtubeImport({
        revision: 2,
        state: 'done',
        update: true,
        updatable: true,
        changes: { songs: 12, playlists: 0 },
      }),
    );
    expect(screen.queryByText('12 new liked songs')).toBeNull();

    bridge.emitSoundcloudImport(
      soundcloudImport({
        revision: 2,
        state: 'done',
        update: true,
        updatable: true,
        changes: { songs: 0, playlists: 2 },
      }),
    );

    expect(await screen.findByText('12 new liked songs, 2 playlists updated')).toBeTruthy();
  });

  it('says when an update stopped', async () => {
    const bridge = await openLibrary();

    bridge.emitYoutubeImport(youtubeImport({ revision: 1, state: 'importing', update: true }));
    bridge.emitYoutubeImport(
      youtubeImport({
        revision: 2,
        state: 'stopped',
        message: 'no network',
        update: true,
        updatable: true,
      }),
    );

    expect(await main().findByText('YouTube Music: The update stopped: no network.')).toBeTruthy();
    expect(screen.queryByText('Already up to date')).toBeNull();
  });
});

describe('an update whose sign-in expired', () => {
  async function expired(updatable: boolean) {
    const bridge = await openLibrary();
    bridge.emitSpotify(spotifyImport({ revision: 1, state: 'importing', update: true }));
    bridge.emitSpotify(
      spotifyImport({ revision: 2, state: 'expired', update: true, updatable }),
    );
  }

  it('says to update again while Update is what logs in', async () => {
    await expired(true);

    expect(
      await main().findByText('Spotify: The sign-in expired. Update again to log in.'),
    ).toBeTruthy();
    await fireEvent.click(await service(/^Spotify$/));
    expect(
      await main().findByText('Your Spotify sign-in expired. Update again to log in.'),
    ).toBeTruthy();
  });

  it('says to log in again when it expired in the playlists', async () => {
    await expired(false);

    expect(
      await main().findByText(
        'Spotify: The sign-in expired. Log in again under Spotify to go on.',
      ),
    ).toBeTruthy();
    await fireEvent.click(await service(/^Spotify$/));
    expect(
      await main().findByText('Your Spotify sign-in expired. Log in again to go on.'),
    ).toBeTruthy();
    expect(chip('Log in again')).toBeTruthy();
  });
});

describe('the notice of an update', () => {
  it('says what changed, or that nothing did', () => {
    expect(changesMessage({ songs: 1, playlists: 1 })).toBe('1 new liked song, 1 playlist updated');
    expect(changesMessage({ songs: 0, playlists: 0 })).toBe('Already up to date');
  });
});
