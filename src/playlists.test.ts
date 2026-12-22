// Making, filling, renaming and removing playlists, through the whole app.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, fakeBridge, playerState, showSearch } from './lib/testing';
import { trackSlice } from './lib/testing/fixtures';
import { deferred } from './lib/testing/deferred';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const pageTitle = () => main().getByRole('heading', { level: 1 }).textContent?.trim();

async function openApp(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await sidebar().findByRole('link', { name: /^night shift, playlist$/i });
  return bridge;
}

async function openNightShift(bridge = fakeBridge()) {
  await openApp(bridge);
  await fireEvent.click(sidebar().getByRole('link', { name: /^night shift, playlist$/i }));
  await waitFor(() => expect(pageTitle()).toBe('Night shift'));
  return bridge;
}

describe('making a playlist', () => {
  it('names it in the sidebar, then opens it', async () => {
    const bridge = await openApp();

    await fireEvent.click(sidebar().getByRole('button', { name: 'New playlist' }));
    const box = sidebar().getByRole<HTMLInputElement>('textbox', {
      name: 'Name of the new playlist',
    });
    await fireEvent.input(box, { target: { value: 'Tunnel mixes' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    await waitFor(() => expect(pageTitle()).toBe('Tunnel mixes'));
    expect(bridge.commands).toContainEqual(['createPlaylist', 'Tunnel mixes']);
    expect(bridge.requested.at(-1)).toEqual({ view: 'playlist', id: 'p2' });
    const newPlaylistLink = sidebar().getByRole('link', { name: 'Tunnel mixes, playlist' });
    const newPlaylistButton = sidebar().getByRole('button', { name: 'New playlist' });
    expect([newPlaylistLink, newPlaylistButton]).toContain(document.activeElement);
    expect(main().getByRole('heading', { name: 'No songs here yet' })).toBeTruthy();
  });

  it('makes nothing from a blank name', async () => {
    const bridge = await openApp();

    await fireEvent.click(sidebar().getByRole('button', { name: 'New playlist' }));
    const box = sidebar().getByRole('textbox', { name: 'Name of the new playlist' });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    expect(bridge.commands).toEqual([]);
  });
});

describe('a playlist that cannot be made', () => {
  async function typeName(name: string) {
    await fireEvent.click(sidebar().getByRole('button', { name: 'New playlist' }));
    const box = sidebar().getByRole<HTMLInputElement>('textbox', {
      name: 'Name of the new playlist',
    });
    await fireEvent.input(box, { target: { value: name } });
    return box;
  }
  const submit = (box: HTMLInputElement) => fireEvent.submit(box.closest('form') as HTMLFormElement);
  const namingBox = () => sidebar().queryByRole('textbox', { name: 'Name of the new playlist' });

  it('keeps the box and the name and says why in the sidebar, until it is saved', async () => {
    const bridge = await openApp();
    bridge.failCommands = 'the disk is full';
    const box = await typeName('Tunnel mixes');

    await submit(box);

    expect(await sidebar().findByRole('textbox', { description: /the disk is full/ })).toBe(box);
    expect(box.getAttribute('aria-invalid')).toBe('true');
    expect(screen.getAllByRole('alert')).toHaveLength(1);

    // Failing alike again says it again, so a screen reader hears it.
    const said = screen.getByRole('alert');
    await submit(box);
    await waitFor(() => expect(said.isConnected).toBe(false));
    expect(await screen.findByRole('alert')).not.toBe(said);
    expect(namingBox()).toBe(box);
    expect(box.value).toBe('Tunnel mixes');

    bridge.failCommands = null;
    await submit(box);

    await waitFor(() => expect(pageTitle()).toBe('Tunnel mixes'));
    expect(namingBox()).toBeNull();
    expect(sidebar().queryByText(/the disk is full/)).toBeNull();
  });

  it('makes one playlist when Enter is pressed twice', async () => {
    const bridge = await openApp();
    const answer = deferred<undefined>();
    bridge.beforeReply = () => answer.promise;
    const box = await typeName('Tunnel mixes');

    await submit(box);
    await submit(box);
    answer.resolve(undefined);

    await waitFor(() => expect(namingBox()).toBeNull());
    expect(bridge.commands.filter(([command]) => command === 'createPlaylist')).toHaveLength(1);
  });

  it('forgets the name and the reason on Escape', async () => {
    const bridge = await openApp();
    bridge.failCommands = 'the disk is full';
    const box = await typeName('Tunnel mixes');
    await submit(box);
    await sidebar().findByText(/the disk is full/);

    await fireEvent.keyDown(box, { key: 'Escape' });
    await fireEvent.click(sidebar().getByRole('button', { name: 'New playlist' }));

    expect((namingBox() as HTMLInputElement).value).toBe('');
    expect(sidebar().queryByText(/the disk is full/)).toBeNull();
  });

  it('leaves a box opened after Escape alone when the earlier save answers', async () => {
    const bridge = await openApp();
    const answer = deferred<undefined>();
    bridge.beforeReply = () => answer.promise;
    const box = await typeName('Tunnel mixes');
    await submit(box);
    await fireEvent.keyDown(box, { key: 'Escape' });
    await typeName('Night drive');

    answer.resolve(undefined);

    await waitFor(() => expect(pageTitle()).toBe('Tunnel mixes'));
    expect((namingBox() as HTMLInputElement).value).toBe('Night drive');
  });

  it('saves from a box opened after Escape though the earlier save has not answered', async () => {
    const bridge = await openApp();
    const answer = deferred<undefined>();
    bridge.beforeReply = () => answer.promise;
    await submit(await typeName('Tunnel mixes'));
    await fireEvent.keyDown(namingBox() as HTMLInputElement, { key: 'Escape' });

    await submit(await typeName('Night drive'));
    answer.resolve(undefined);

    await waitFor(() => expect(namingBox()).toBeNull());
    expect(bridge.commands.filter(([command]) => command === 'createPlaylist')).toEqual([
      ['createPlaylist', 'Tunnel mixes'],
      ['createPlaylist', 'Night drive'],
    ]);
  });
});

describe('adding songs', () => {
  async function openResults(bridge = fakeBridge()) {
    bridge.accountStatus = 'connected';
    bridge.remembered = { query: '', filter: 'all', kind: 'all' };
    await openApp(bridge);
    await showSearch();
    await main().findByRole('region', { name: 'Songs' });
    return bridge;
  }

  const picker = async () => within(await screen.findByRole('dialog'));

  it('puts a search result in the chosen playlist', async () => {
    const bridge = await openResults();

    await fireEvent.click(main().getByRole('button', { name: /^Add Harbor Lights to a playlist$/ }));
    await fireEvent.click(await (await picker()).findByRole('button', { name: /^Night shift/ }));

    expect(bridge.commands).toEqual([['addToPlaylist', 'night-shift', 't1']]);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(bridge.lists[0].entries).toHaveLength(3);
    expect(
      await sidebar().findByRole('link', { name: /^night shift, playlist$/i }),
    ).toBeTruthy();
  });

  it('adds the same song again as a second entry', async () => {
    const bridge = await openResults();
    for (let again = 0; again < 2; again += 1) {
      await fireEvent.click(
        main().getByRole('button', { name: /^Add Harbor Lights to a playlist$/ }),
      );
      await fireEvent.click(await (await picker()).findByRole('button', { name: /^Night shift/ }));
      await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    }

    expect(bridge.lists[0].entries.map((entry) => entry.id)).toEqual(['n1', 'n2', 't1', 't1']);
  });

  it('makes a playlist for the song and puts it in', async () => {
    const bridge = await openResults();

    await fireEvent.click(main().getByRole('button', { name: /^Add Lamplighter to a playlist$/ }));
    const box = (await picker()).getByRole('textbox', { name: 'Name of a new playlist' });
    await fireEvent.input(box, { target: { value: 'Fresh' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(bridge.commands).toEqual([
      ['createPlaylist', 'Fresh'],
      ['addToPlaylist', 'p2', 't2'],
    ]);
  });

  it('closes with Escape and adds nothing', async () => {
    const bridge = await openResults();
    await fireEvent.click(main().getByRole('button', { name: /^Add Harbor Lights to a playlist$/ }));

    await fireEvent.keyDown(await screen.findByRole('dialog'), { key: 'Escape' });

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('does not play the song when its add button is pressed', async () => {
    const bridge = await openResults();

    await fireEvent.click(main().getByRole('button', { name: /^Add Harbor Lights to a playlist$/ }));

    expect(bridge.commands).toEqual([]);
  });
});

/** Picks from the menu behind the "more" button of the playlist's head. */
async function chooseMore(item: string) {
  await fireEvent.click(main().getByRole('button', { name: /^More options for/ }));
  await fireEvent.click(main().getByRole('menuitem', { name: item }));
}

describe('a playlist page', () => {
  it('plays the playlist from the row, by its place and id', async () => {
    const bridge = await openNightShift();

    await fireEvent.click(await main().findByRole('button', { name: /^Play Track 2 by/ }));

    expect(bridge.commands).toEqual([['playList', { kind: 'playlist', id: 'night-shift' }, 1, 'n2']]);
  });

  it('removes the entry of a row and shows the new count', async () => {
    const bridge = await openNightShift();

    await fireEvent.click(
      await main().findByRole('button', { name: 'Remove Track 1 from this playlist' }),
    );

    expect(bridge.commands).toEqual([['removeFromPlaylist', 'night-shift', 0, 'n1']]);
    await waitFor(() => expect(screen.getByRole('main').textContent).toContain('1 song'));
    await waitFor(() => expect(main().queryByText('Track 1')).toBeNull());
    expect(main().getByText('Track 2')).toBeTruthy();
  });

  it('renames the playlist', async () => {
    const bridge = await openNightShift();

    await chooseMore('Rename');
    const box = main().getByRole<HTMLInputElement>('textbox', { name: 'Playlist name' });
    await fireEvent.input(box, { target: { value: 'Late shift' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    await waitFor(() => expect(pageTitle()).toBe('Late shift'));
    expect(bridge.commands).toEqual([['renamePlaylist', 'night-shift', 'Late shift']]);
    expect(sidebar().getByRole('link', { name: 'Late shift, playlist' })).toBeTruthy();
  });

  it('asks before deleting, then returns to the Library', async () => {
    const bridge = await openNightShift();

    await chooseMore('Delete playlist');
    expect(bridge.commands).toEqual([]);
    const question = await screen.findByRole('dialog', { name: 'Delete this playlist?' });
    expect(within(question).getByText('Night shift')).toBeTruthy();
    await fireEvent.click(within(question).getByRole('button', { name: 'Keep it' }));
    expect(screen.queryByRole('dialog', { name: 'Delete this playlist?' })).toBeNull();
    expect(bridge.commands).toEqual([]);
    await chooseMore('Delete playlist');
    await fireEvent.click(
      within(await screen.findByRole('dialog', { name: 'Delete this playlist?' })).getByRole(
        'button',
        { name: /^Delete the playlist/ },
      ),
    );

    await waitFor(() => expect(pageTitle()).toBe('Library'));
    expect(bridge.commands).toEqual([['deletePlaylist', 'night-shift']]);
    expect(await sidebar().findByText('No playlists yet')).toBeTruthy();
  });

  it('deletes a playlist that is filtered without asking for it again', async () => {
    const bridge = fakeBridge();
    // As Tauri delivers them: the page hears the playlist is gone a task before
    // it is told to leave, and what it asks in between is answered after that.
    const later = <A extends unknown[], R>(ask: (...args: A) => Promise<R>) =>
      (...args: A) =>
        new Promise<R>((done, failed) => setTimeout(() => ask(...args).then(done, failed)));
    const onNavigationChanged = bridge.onNavigationChanged.bind(bridge);
    bridge.onNavigationChanged = (handler) =>
      onNavigationChanged((change) => setTimeout(() => handler(change)));
    bridge.findInPlaylist = later(bridge.findInPlaylist.bind(bridge));
    bridge.getPlaylistSlice = later(bridge.getPlaylistSlice.bind(bridge));
    bridge.lists[0].entries = trackSlice(0, 10, 10).tracks;
    await openNightShift(bridge);
    await fireEvent.input(main().getByRole('searchbox', { name: 'Search in this playlist' }), {
      target: { value: 'track' },
    });
    await main().findByText('10 matches');

    await chooseMore('Delete playlist');
    await fireEvent.click(
      within(await screen.findByRole('dialog', { name: 'Delete this playlist?' })).getByRole(
        'button',
        { name: /^Delete the playlist/ },
      ),
    );

    await waitFor(() => expect(pageTitle()).toBe('Library'));
    // Long enough for any answer still on its way.
    await new Promise((done) => setTimeout(done, 20));
    expect(screen.queryByText(/there is no playlist/)).toBeNull();
  });

  it('cancels the delete question on Escape', async () => {
    const bridge = await openNightShift();

    await chooseMore('Delete playlist');
    const question = await screen.findByRole('dialog', { name: 'Delete this playlist?' });
    await fireEvent.keyDown(within(question).getByRole('button', { name: 'Keep it' }), { key: 'Escape' });

    expect(screen.queryByRole('dialog', { name: 'Delete this playlist?' })).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('renames and deletes from the sidebar playlist menu', async () => {
    const bridge = await openApp();

    await fireEvent.contextMenu(sidebar().getByRole('link', { name: /^night shift, playlist$/i }));
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Rename' }));
    expect(await main().findByRole('textbox', { name: 'Playlist name' })).toBeTruthy();
    await fireEvent.keyDown(main().getByRole('textbox', { name: 'Playlist name' }), { key: 'Escape' });

    await fireEvent.contextMenu(sidebar().getByRole('link', { name: /^night shift, playlist$/i }));
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Delete playlist' }));
    const question = await screen.findByRole('dialog', { name: 'Delete this playlist?' });
    expect(bridge.commands).toEqual([]);

    await fireEvent.click(within(question).getByRole('button', { name: /^Delete the playlist/ }));
    await waitFor(() => expect(bridge.commands).toEqual([['deletePlaylist', 'night-shift']]));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Delete this playlist?' })).toBeNull());
  });

  it('moves a song up or down from its row menu', async () => {
    const bridge = await openNightShift();
    const first = await main().findByRole('row', { name: /Track 1/ });

    await fireEvent.contextMenu(first);
    expect(screen.queryByRole('menuitem', { name: 'Move up' })).toBeNull();
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Move down' }));

    expect(bridge.commands).toEqual([['movePlaylistEntry', 'night-shift', 0, 1, 'n1']]);
    await waitFor(() => expect(bridge.lists[0].entries.map((row) => row.id)).toEqual(['n2', 'n1']));
  });

  it('says so when its playlist is gone', async () => {
    const bridge = await openNightShift();

    bridge.lists = [];
    bridge.emitPlaylists({ revision: 30, playlists: [], changed: 'night-shift' });

    expect(await main().findByRole('heading', { name: 'This playlist is gone' })).toBeTruthy();
  });
});

describe('an imported playlist', () => {
  async function openImported(bridge = fakeBridge()) {
    bridge.lists[0].importedFrom = 'spotify';
    bridge.lists[0].remoteId = 'abc';
    render(App, { props: appStores(bridge) });
    await fireEvent.click(await sidebar().findByRole('link', { name: /^night shift, playlist from Spotify$/i }));
    await waitFor(() => expect(pageTitle()).toBe('Night shift'));
    return bridge;
  }

  it('is renamed and its songs removed like any playlist', async () => {
    const bridge = await openImported();

    await fireEvent.click(
      await main().findByRole('button', { name: 'Remove Track 1 from this playlist' }),
    );
    await chooseMore('Rename');
    const box = main().getByRole<HTMLInputElement>('textbox', { name: 'Playlist name' });
    await fireEvent.input(box, { target: { value: 'Mine' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    await waitFor(() => expect(pageTitle()).toBe('Mine'));
    expect(bridge.commands).toEqual([
      ['removeFromPlaylist', 'night-shift', 0, 'n1'],
      ['renamePlaylist', 'night-shift', 'Mine'],
    ]);
  });

  it('can be picked for a song', async () => {
    const bridge = await openImported();

    await fireEvent.click(await main().findByRole('button', { name: /^Add Track 1 to a playlist$/ }));
    await fireEvent.click(
      await within(await screen.findByRole('dialog')).findByRole('button', { name: /^Night shift/ }),
    );

    expect(bridge.commands).toEqual([['addToPlaylist', 'night-shift', 'n1']]);
  });

  it('is hidden from the page menu, leaves the sidebar and comes back from Settings', async () => {
    const bridge = await openImported();

    await chooseMore('Hide playlist');

    await waitFor(() => expect(pageTitle()).toBe('Library'));
    expect(bridge.commands).toEqual([['setPlaylistHidden', 'night-shift', true]]);
    expect(sidebar().queryByRole('link', { name: /^night shift/i })).toBeNull();
    expect(await sidebar().findByText('No playlists yet')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Hidden playlists (1)' }, { timeout: 5000 }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Show Night shift again' }));

    await waitFor(() =>
      expect(sidebar().getByRole('link', { name: /^night shift, playlist from Spotify$/i })).toBeTruthy(),
    );
    expect(bridge.commands.at(-1)).toEqual(['setPlaylistHidden', 'night-shift', false]);
    expect(await screen.findByText('No playlists are hidden.')).toBeTruthy();
  });

  it('is hidden from the sidebar menu', async () => {
    const bridge = await openImported();

    await fireEvent.contextMenu(
      sidebar().getByRole('link', { name: /^night shift, playlist from Spotify$/i }),
    );
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Hide playlist' }));

    await waitFor(() => expect(bridge.commands).toEqual([['setPlaylistHidden', 'night-shift', true]]));
    await waitFor(() => expect(sidebar().queryByRole('link', { name: /^night shift/i })).toBeNull());
  });

  it('is hidden or renamed, never deleted, from the page and sidebar menus', async () => {
    const bridge = await openImported();

    await fireEvent.click(main().getByRole('button', { name: /^More options for/ }));
    expect(main().getByRole('menuitem', { name: 'Hide playlist' })).toBeTruthy();
    expect(main().queryByRole('menuitem', { name: 'Delete playlist' })).toBeNull();
    await fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' });

    await fireEvent.contextMenu(
      sidebar().getByRole('link', { name: /^night shift, playlist from Spotify$/i }),
    );
    expect(screen.getByRole('menuitem', { name: 'Rename' })).toBeTruthy();
    expect(screen.queryByRole('menuitem', { name: 'Delete playlist' })).toBeNull();
    expect(bridge.commands).toEqual([]);
  });

  it('restores a deleted imported playlist from the folded list in Settings', async () => {
    const bridge = fakeBridge();
    bridge.ignored = [{ kind: 'spotify', remoteId: 'abc', name: 'Road trip', ignoredAt: 5 }];
    render(App, { props: appStores(bridge) });

    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Deleted imported playlists (1)' }, { timeout: 5000 }),
    );
    await fireEvent.click(await screen.findByRole('button', { name: 'Import Road trip again' }));

    expect(bridge.commands).toEqual([['unignorePlaylist', 'spotify', 'abc']]);
    // Nothing left to restore: the whole section is gone.
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /^Deleted imported playlists/ })).toBeNull(),
    );
    expect(screen.queryByText('Deleted imported playlists')).toBeNull();
    expect(screen.queryByText('No imported playlists were deleted.')).toBeNull();
  });
});

describe('saving the queue as a playlist', () => {
  async function openSaving() {
    const bridge = fakeBridge();
    await openApp(bridge);
    bridge.emitPlayer(playerState({ upcoming: 2, queueRevision: 1 }));
    // Rust says when the panel is open.
    bridge.emit({
      route: { view: 'home' },
      queueOpen: true,
      canGoBack: false,
      canGoForward: false,
      entry: 0,
      revision: 1,
    });
    const button = await screen.findByRole('button', { name: 'Save as playlist' });
    button.focus();
    await fireEvent.click(button);
    const dialog = await screen.findByRole('dialog', { name: 'Save queue as playlist' });
    const box = within(dialog).getByRole<HTMLInputElement>('textbox', {
      name: 'Name of a new playlist',
    });
    return { bridge, button, dialog, box };
  }

  it('asks for a name, saves it and says so', async () => {
    const { bridge, button, dialog, box } = await openSaving();
    expect(document.activeElement).toBe(box);
    const save = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Save' });
    expect(save.disabled).toBe(true);

    await fireEvent.input(box, { target: { value: 'Tonight' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    await waitFor(() => expect(screen.getByText('Saved the queue as “Tonight”')).toBeTruthy());
    expect(bridge.commands).toContainEqual(['saveQueueAsPlaylist', 'Tonight']);
    expect(sidebar().getByRole('link', { name: 'Tonight, playlist' })).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.activeElement).toBe(button);
  });

  it('keeps the name and says why when the save fails', async () => {
    const { bridge, dialog, box } = await openSaving();
    bridge.failCommands = 'the library failed';

    await fireEvent.input(box, { target: { value: 'Tonight' } });
    await fireEvent.submit(box.closest('form') as HTMLFormElement);

    const alert = await within(dialog).findByRole('alert');
    expect(alert.textContent).toContain('the library failed');
    expect(box.value).toBe('Tonight');

    // The next try may go through.
    bridge.failCommands = null;
    await fireEvent.submit(box.closest('form') as HTMLFormElement);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(sidebar().getByRole('link', { name: 'Tonight, playlist' })).toBeTruthy();
  });

  it('makes one playlist from two submits, and stays open until it is made', async () => {
    const { bridge, dialog, box } = await openSaving();
    const reply = deferred<undefined>();
    bridge.beforeReply = (name) => (name === 'saveQueueAsPlaylist' ? reply.promise : undefined);
    const form = box.closest('form') as HTMLFormElement;
    const save = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Save' });

    await fireEvent.input(box, { target: { value: 'Tonight' } });
    await fireEvent.submit(form);
    expect(save.disabled).toBe(true);
    await fireEvent.submit(form);
    await fireEvent.keyDown(box, { key: 'Escape' });
    expect(screen.getByRole('dialog')).toBeTruthy();

    reply.resolve(undefined);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    const saves = bridge.commands.filter(([name]) => name === 'saveQueueAsPlaylist');
    expect(saves).toHaveLength(1);
  });

  it('saves nothing on Escape and gives the focus back', async () => {
    const { bridge, button, box } = await openSaving();

    await fireEvent.keyDown(box, { key: 'Escape' });

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(bridge.commands.map(([name]) => name)).not.toContain('saveQueueAsPlaylist');
    expect(document.activeElement).toBe(button);
  });
});
