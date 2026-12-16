import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, youtubeImport } from '../testing';
import { LibraryStore } from '../stores/library.svelte';
import { PlaylistsStore } from '../stores/playlists.svelte';
import { YoutubeImportStore } from '../stores/youtubeImport.svelte';
import type { AccountStatus, YoutubeImport as YoutubeImportState } from '../ipc';
import YoutubeImport from './YoutubeImport.svelte';

interface Options {
  account?: AccountStatus | null;
  error?: string | null;
}

function open(status: YoutubeImportState | null, options: Options = {}) {
  const bridge = fakeBridge();
  const imports = new YoutubeImportStore(bridge);
  imports.status = status;
  imports.error = options.error ?? null;
  const library = new LibraryStore(bridge);
  const playlists = new PlaylistsStore(bridge);
  const onsettings = vi.fn();
  const account = options.account === undefined ? 'connected' : options.account;
  render(YoutubeImport, { imports, library, playlists, account, onqueue: vi.fn(), onsettings });
  return { bridge, onsettings };
}

const button = (name: string) => screen.queryByRole('button', { name });

describe('YoutubeImport', () => {
  it('offers the import while YouTube Music is connected', async () => {
    const { bridge } = open(youtubeImport({ state: 'idle' }));

    expect(screen.getByText('Nothing imported yet')).toBeTruthy();
    expect(button('Open Settings')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'Import from YouTube Music' }));

    expect(bridge.commands).toEqual([['importFromYoutube']]);
  });

  it.each([
    ['disconnected', 0, /YouTube Music is not connected/],
    ['disconnected', 12, /YouTube Music is not connected/],
    ['expired', 12, /Your YouTube Music sign-in has expired/],
  ] as const)(
    'sends the user to Settings instead while the account is %s with %i songs',
    async (account, imported, text) => {
      const { onsettings } = open(youtubeImport({ state: 'idle', imported, updatable: imported > 0 }), {
        account,
      });

      expect(button('Import from YouTube Music')).toBeNull();
      expect(button('Update')).toBeNull();
      expect(button('More import actions')).toBeNull();
      expect(screen.getByRole('status').textContent).toMatch(text);
      expect(screen.getAllByRole('button', { name: 'Open Settings' })).toHaveLength(1);
      await fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));

      expect(onsettings).toHaveBeenCalledOnce();
    },
  );

  it('says the import is not available and offers nothing when it failed', () => {
    open(null, { error: 'there is no library to import into' });

    expect(screen.getByRole('alert').textContent).toContain(
      'The YouTube Music import is not available. Details: there is no library',
    );
    expect(button('Import from YouTube Music')).toBeNull();
    expect(button('Cancel import')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('says how far the liked songs have been read', () => {
    open(youtubeImport({ state: 'importing', read: 3 }));

    expect(screen.getByText('Importing your liked songs: 3 read')).toBeTruthy();
    expect(button('Import from YouTube Music')).toBeNull();
    expect(button('Cancel import')).toBeTruthy();
  });

  it('says how far the playlists have come', () => {
    open(youtubeImport({ state: 'importing', read: 2, playlists: { done: 1, total: 3 } }));

    expect(screen.getByRole('status').textContent).toMatch(/Importing playlists: 1 of\s+3/);
  });

  it.each([
    [youtubeImport({ state: 'paused' }), /was not finished/, 'Resume import'],
    [
      youtubeImport({ state: 'stopped', message: 'YouTube Music asked Lumen to slow down' }),
      /stopped: YouTube Music asked Lumen to slow down/,
      'Try again',
    ],
  ])('offers to go on or to cancel when it is $state', async (status, text, label) => {
    const { bridge } = open(status);

    expect(screen.getByText(text)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: label }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel import' }));

    expect(bridge.commands).toEqual([['importFromYoutube'], ['cancelYoutubeImport']]);
  });

  it('can still be cancelled once the sign-in has expired', () => {
    open(youtubeImport({ state: 'stopped', message: 'the YouTube Music session has expired' }), {
      account: 'expired',
    });

    expect(button('Try again')).toBeNull();
    expect(button('Cancel import')).toBeTruthy();
  });

  it('offers to import again after a done import and not to cancel it', () => {
    open(youtubeImport({ state: 'done', read: 1 }));

    expect(screen.getByText('Import finished')).toBeTruthy();
    expect(button('Import from YouTube Music')).toBeTruthy();
    expect(button('Cancel import')).toBeNull();
  });
});
