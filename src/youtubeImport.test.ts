// The YouTube Music import, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import type { TrackRow } from './lib/ipc';
import { appStores, fakeBridge, tracks, youtubeImport } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const button = (name: string | RegExp) => main().getByRole('button', { name });

const liked = (title: string, id: string): TrackRow => ({
  ...tracks()[0],
  id,
  title,
  sources: [{ source: 'youtube', badge: 'YT' }],
});

async function openImport(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getYoutubeImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await fireEvent.click(await main().findByRole('button', { name: /^YouTube\s+Music$/ }));
  // The imported songs are listed under the Liked songs chip.
  await fireEvent.click(main().getByRole('radio', { name: 'Liked songs' }));
  return bridge;
}

describe('the YouTube Music import', () => {
  it('offers the import once YouTube Music is connected and asks Rust for it', async () => {
    const bridge = await openImport();

    await fireEvent.click(
      await main().findByRole('button', { name: 'Import from YouTube Music' }),
    );

    expect(bridge.commands).toEqual([['importFromYoutube']]);
  });

  it('shows the progress and the liked songs as they arrive, and plays them', async () => {
    const bridge = await openImport();

    bridge.youtubeSongs = [liked('Harbor Lights', 'y1')];
    bridge.emitYoutubeImport(
      youtubeImport({ revision: 1, state: 'importing', imported: 1, read: 1 }),
    );

    expect(await main().findByText('Importing your liked songs: 1 read')).toBeTruthy();
    expect(await main().findByText('Harbor Lights')).toBeTruthy();

    bridge.youtubeSongs = [...bridge.youtubeSongs, liked('Lamplighter', 'y2')];
    bridge.emitYoutubeImport(youtubeImport({ revision: 2, state: 'done', imported: 2, read: 2 }));

    expect(await main().findByText('Lamplighter')).toBeTruthy();
    expect(main().getByText('Import finished')).toBeTruthy();

    await fireEvent.click(button('Play Lamplighter by ' + tracks()[0].artists.join(', ')));
    expect(bridge.commands).toContainEqual(['playList', { kind: 'youtube' }, 1, 'y2']);
  });

  it('opens the imported songs from their tile on the Library page', async () => {
    const bridge = fakeBridge();
    bridge.youtubeImported = youtubeImport({ state: 'done', imported: 1, read: 1 });
    bridge.youtubeSongs = [liked('Harbor Lights', 'y1')];
    render(App, { props: appStores(bridge) });
    await waitFor(() => expect(bridge.calls).toContain('getYoutubeImport'));
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

    await fireEvent.click(
      await main().findByRole('button', { name: /YouTube\s+Music likes/ }),
    );

    expect(
      await main().findByRole('region', { name: /^Imported from YouTube Music/ }),
    ).toBeTruthy();
    expect(await main().findByText('Harbor Lights')).toBeTruthy();
  });

  it('marks an imported playlist and lets it be renamed or hidden, not deleted', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'youtube';
    render(App, { props: appStores(bridge) });

    const link = await sidebar().findByRole('link', {
      name: /^Night shift, playlist from YouTube\s+Music$/,
    });
    await fireEvent.click(link);

    expect(await main().findByText('Playlist from YouTube Music')).toBeTruthy();
    await fireEvent.click(button(/^More options for/));
    for (const name of ['Rename', 'Hide playlist']) {
      expect(main().getByRole('menuitem', { name })).toBeTruthy();
    }
    expect(main().queryByRole('menuitem', { name: 'Delete playlist' })).toBeNull();
  });

  it('says why when Rust has no import', async () => {
    const bridge = fakeBridge();
    bridge.failYoutubeImport = 'there is no library to import into';

    await openImport(bridge);

    expect((await main().findByRole('alert')).textContent).toContain('no library');
  });
});
