import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { PlaylistsStore } from './playlists.svelte';
import { FIRST_RETRY_MS } from './trackWindow.svelte';

function setUp() {
  const bridge = fakeBridge();
  return { bridge, playlists: new PlaylistsStore(bridge) };
}

describe('PlaylistsStore', () => {
  afterEach(() => vi.useRealTimers());

  it('knows nothing before Rust has said, then mirrors the list', async () => {
    const { bridge, playlists } = setUp();
    expect(playlists.playlists).toBeNull();

    await playlists.connect();

    expect(playlists.playlists?.map((p) => p.name)).toEqual(['Night shift']);
    expect(bridge.calls).toEqual(['onPlaylistsChanged', 'getPlaylists']);
  });

  it('follows the events that answer a change', async () => {
    const { playlists } = setUp();
    await playlists.connect();

    const made = await playlists.create('  Tunnel mixes ');
    await playlists.add(made?.id ?? '', 't1');

    expect(playlists.playlists?.map((p) => [p.name, p.trackCount])).toEqual([
      ['Night shift', 2],
      ['Tunnel mixes', 1],
    ]);
    expect(playlists.version(made?.id ?? '')).toBeGreaterThan(0);
    expect(playlists.version('night-shift')).toBe(0);
  });

  it('drops an event older than one it has', async () => {
    const { bridge, playlists } = setUp();
    await playlists.connect();
    bridge.emitPlaylists({ revision: 9, playlists: [], changed: 'night-shift' });

    bridge.emitPlaylists({
      revision: 4,
      playlists: [{ id: 'old', name: 'Old', trackCount: 0, durationMs: 0, withoutLength: 0, coverTrack: null, importedFrom: null }],
      changed: 'old',
    });

    expect(playlists.playlists).toEqual([]);
    expect(playlists.version('old')).toBe(0);
  });

  it('renames, removes entries and deletes through Rust', async () => {
    const { bridge, playlists } = setUp();
    await playlists.connect();

    await playlists.rename('night-shift', 'Late');
    await playlists.removeEntry('night-shift', 0, 'n1');
    await playlists.remove('night-shift');

    expect(bridge.commands).toEqual([
      ['renamePlaylist', 'night-shift', 'Late'],
      ['removeFromPlaylist', 'night-shift', 0, 'n1'],
      ['deletePlaylist', 'night-shift'],
    ]);
    expect(playlists.playlists).toEqual([]);
  });

  it('hides and shows a playlist, and keeps the list of hidden ones', async () => {
    const { bridge, playlists } = setUp();
    await playlists.connect();
    await playlists.loadManaged();
    expect(playlists.hidden).toEqual([]);

    await playlists.setHidden('night-shift', true);

    expect(playlists.playlists).toEqual([]);
    expect(playlists.hidden?.map((p) => p.name)).toEqual(['Night shift']);
    await playlists.setHidden('night-shift', false);
    expect(playlists.playlists?.map((p) => p.name)).toEqual(['Night shift']);
    expect(playlists.hidden).toEqual([]);
    expect(bridge.commands).toEqual([
      ['setPlaylistHidden', 'night-shift', true],
      ['setPlaylistHidden', 'night-shift', false],
    ]);
  });

  it('restores a deleted imported playlist', async () => {
    const { bridge, playlists } = setUp();
    bridge.ignored = [{ kind: 'youtube', remoteId: 'PL9', name: 'Mix', ignoredAt: 3 }];
    await playlists.loadManaged();
    expect(playlists.ignored).toHaveLength(1);

    const [gone] = playlists.ignored ?? [];
    await playlists.restoreIgnored(gone);

    expect(bridge.commands).toEqual([['unignorePlaylist', 'youtube', 'PL9']]);
    expect(playlists.ignored).toEqual([]);
  });

  it('moves an entry through Rust', async () => {
    const { bridge, playlists } = setUp();
    await playlists.connect();

    await playlists.moveEntry('night-shift', 0, 1, 'n1');

    expect(bridge.commands).toEqual([['movePlaylistEntry', 'night-shift', 0, 1, 'n1']]);
    expect(bridge.lists[0].entries.map((row) => row.id)).toEqual(['n2', 'n1']);
  });

  it('says why Rust refused, and keeps what it has', async () => {
    const { playlists } = setUp();
    await playlists.connect();

    const made = await playlists.create('   ');

    expect(made).toBeNull();
    expect(playlists.error).toBe('a playlist needs a name');
    expect(playlists.playlists).toHaveLength(1);
    await playlists.rename('night-shift', 'Fine');
    expect(playlists.error).toBeNull();
  });

  it('raises a playlist slice error only once while its retry streak continues', async () => {
    vi.useFakeTimers();
    const { bridge, playlists } = setUp();
    bridge.failSlices = 'playlist unavailable';
    const window = playlists.windowOf('night-shift', 2);

    window.show(0, 20);
    await vi.advanceTimersByTimeAsync(0);
    const failedAt = playlists.failedAt;
    expect(playlists.error).toBe('playlist unavailable');

    playlists.error = null;
    await vi.advanceTimersByTimeAsync(FIRST_RETRY_MS);

    expect(playlists.error).toBeNull();
    expect(playlists.failedAt).toBe(failedAt);
    window.stop();
  });

  it('holds the song being chosen for until the choice is over', () => {
    const { playlists } = setUp();

    playlists.choose({ trackId: 't1', title: 'Harbor Lights' });
    expect(playlists.picking).toEqual({ trackId: 't1', title: 'Harbor Lights' });
    playlists.stopChoosing();

    expect(playlists.picking).toBeNull();
  });

  it('stops listening', async () => {
    const { bridge, playlists } = setUp();

    const stop = await playlists.connect();
    stop();

    expect(bridge.playlistListeners).toBe(0);
  });

  it('pulls new songs for a playlist and says how many came', async () => {
    const { bridge, playlists } = setUp();
    bridge.pullAdded = 3;
    await playlists.connect();

    expect(await playlists.pull('night-shift')).toEqual({ added: 3, signingIn: false });

    expect(bridge.commands).toEqual([['pullPlaylistUpdates', 'night-shift']]);
    expect(playlists.error).toBeNull();
  });

  it('says nothing came and why when a pull fails', async () => {
    const { bridge, playlists } = setUp();
    await playlists.connect();
    bridge.failCommands = 'Spotify needs a new sign-in';

    expect(await playlists.pull('night-shift')).toBeNull();

    expect(playlists.error).toBe('Spotify needs a new sign-in');
  });
});
