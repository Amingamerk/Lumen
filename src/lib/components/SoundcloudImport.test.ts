import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, soundcloudImport } from '../testing';
import { LibraryStore } from '../stores/library.svelte';
import { PlaylistsStore } from '../stores/playlists.svelte';
import { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
import type { SoundcloudImport as SoundcloudImportState, SoundcloudStatus } from '../ipc';
import SoundcloudImport from './SoundcloudImport.svelte';

vi.mock('../ipc', async (original) => ({
  ...(await original<typeof import('../ipc')>()),
}));

interface Options {
  error?: string | null;
  account?: SoundcloudStatus['account'] | null;
  showSongs?: boolean;
}

function open(status: SoundcloudImportState | null, options: Options = {}) {
  const bridge = fakeBridge();
  const imports = new SoundcloudImportStore(bridge);
  imports.status = status;
  imports.error = options.error ?? null;
  const library = new LibraryStore(bridge);
  const playlists = new PlaylistsStore(bridge);
  const onqueue = vi.fn();
  const onsettings = vi.fn();
  const account = options.account === undefined ? 'connected' : options.account;
  const { showSongs } = options;
  render(SoundcloudImport, { imports, library, playlists, account, showSongs, onqueue, onsettings });
  return { bridge, onsettings };
}

describe('SoundcloudImport', () => {
  it.each([
    ['disconnected', 0, /SoundCloud is not connected/],
    ['disconnected', 12, /SoundCloud is not connected/],
    ['expired', 12, /Your SoundCloud sign-in has expired/],
  ] as const)(
    'offers only Settings while the account is %s with %i songs',
    async (account, imported, text) => {
      const { onsettings } = open(
        soundcloudImport({ state: 'done', imported, updatable: imported > 0 }),
        { account },
      );

      expect(screen.getByRole('status').textContent).toMatch(text);
      expect(screen.getAllByRole('button', { name: 'Open Settings' })).toHaveLength(1);
      expect(screen.queryByRole('button', { name: 'Update' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'More import actions' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Import from SoundCloud' })).toBeNull();
      await fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));
      expect(onsettings).toHaveBeenCalledOnce();
    },
  );

  it('offers an update and a full import in the menu', async () => {
    const { bridge } = open(soundcloudImport({ state: 'done', imported: 3, updatable: true }));

    await fireEvent.click(screen.getByRole('button', { name: 'Update' }));
    await fireEvent.click(screen.getByRole('button', { name: 'More import actions' }));
    expect(screen.getAllByRole('menuitem')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Import again' }));

    expect(bridge.commands).toEqual([['updateFromSoundcloud'], ['importFromSoundcloud']]);
  });

  it('is only a header without its songs', () => {
    open(soundcloudImport({ state: 'done', imported: 3, updatable: true }), { showSongs: false });

    expect(screen.getByRole('button', { name: 'Update' })).toBeTruthy();
    expect(screen.queryByRole('region', { name: /^Imported from SoundCloud/ })).toBeNull();
  });

  it('offers to start the import and shows the empty state while none has come in', async () => {
    const { bridge } = open(soundcloudImport({ state: 'idle' }));

    expect(screen.getByText('Nothing imported yet')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Import from SoundCloud' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Import from SoundCloud' }));
    expect(bridge.commands).toEqual([['importFromSoundcloud']]);
  });

  it('says the import is not available and offers nothing when it failed', () => {
    open(null, { error: 'there is no library to import into' });

    expect(screen.getByText(/The SoundCloud import is not available. Details: there is no library/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Import from SoundCloud' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Cancel import' })).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('says how far the liked songs have been read', async () => {
    open(soundcloudImport({ state: 'importing', imported: 0, read: 3, playlists: null }));

    expect(await screen.findByText('Importing your likes: 3 read')).toBeTruthy();
  });

  it('says how far the playlists have come', async () => {
    open(soundcloudImport({ state: 'importing', imported: 0, read: 2, playlists: { done: 1, total: 3 } }));

    expect(await screen.findByText('Importing playlists: 1 of 3')).toBeTruthy();
  });

  it('offers to go on after a pause and to cancel while it runs', async () => {
    const { bridge } = open(soundcloudImport({ state: 'paused', imported: 0, read: 1, playlists: null }));

    expect(await screen.findByText(/The last import was not finished/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Resume import' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Cancel import' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Resume import' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel import' }));
    expect(bridge.commands).toEqual([['importFromSoundcloud'], ['cancelSoundcloudImport']]);
  });

  it('offers to try again after the import stopped', async () => {
    const { bridge } = open(
      soundcloudImport({ state: 'stopped', message: 'SoundCloud asked Lumen to slow down', imported: 0, read: 2, playlists: null }),
    );

    expect(await screen.findByText(/The import stopped: SoundCloud asked Lumen to slow down/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(bridge.commands).toEqual([['importFromSoundcloud']]);
  });

  it('offers to import again after a done import and not to cancel it', async () => {
    open(soundcloudImport({ state: 'done', imported: 0, read: 1 }));

    expect(await screen.findByText('Import finished')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Import from SoundCloud' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Cancel import' })).toBeNull();
  });
});
