import { describe, expect, it } from 'vitest';
import { deferred, fakeBridge, tracks } from '../testing';
import { LibraryStore, MAX_KNOWN_LIKES } from './library.svelte';

function setUp() {
  const bridge = fakeBridge();
  return { bridge, library: new LibraryStore(bridge) };
}

describe('LibraryStore', () => {
  it('knows nothing before it connects', () => {
    const { bridge, library } = setUp();

    expect(library.summary).toBeNull();
    expect(library.isLiked('t1')).toBe(false);
    expect(bridge.calls).toEqual([]);
  });

  it('listens first, then takes the summary Rust has', async () => {
    const { bridge, library } = setUp();
    bridge.likedIds = ['t1', 't2'];

    await library.connect();

    expect(bridge.calls).toEqual([
      'onLikesChanged',
      'onHistoryChanged',
      'onPrivateSessionChanged',
      'getLibrarySummary',
      'getPrivateSession',
    ]);
    expect(library.summary).toEqual({ revision: 0, likedCount: 2, playedCount: 0, problem: null });
    expect(library.privateSession).toBe(false);
  });

  it('mirrors private session toggles and external events', async () => {
    const { bridge, library } = setUp();
    await library.connect();

    await library.setPrivateSession(true);
    expect(bridge.commands).toContainEqual(['setPrivateSession', true]);
    expect(library.privateSession).toBe(true);

    bridge.emitPrivateSession(false);
    expect(library.privateSession).toBe(false);
  });

  it('asks only about songs it has not heard of, and keeps the liked ones', async () => {
    const { bridge, library } = setUp();
    bridge.likedIds = ['t2'];
    await library.connect();

    await library.watch(['t1', 't2']);
    await library.watch(['t1', 't2']);

    expect(bridge.likedAsked).toEqual([['t1', 't2']]);
    expect(library.isLiked('t2')).toBe(true);
    expect(library.isLiked('t1')).toBe(false);
  });

  it('likes through Rust and shows the like when the event arrives', async () => {
    const { bridge, library } = setUp();
    await library.connect();
    const before = library.revision;

    await library.toggle('t1');

    expect(bridge.commands).toEqual([['likeTrack', 't1']]);
    expect(library.isLiked('t1')).toBe(true);
    expect(library.summary?.likedCount).toBe(1);
    expect(library.revision).toBeGreaterThan(before);
  });

  it('unlikes a liked song', async () => {
    const { bridge, library } = setUp();
    await library.connect();
    await library.toggle('t1');

    await library.toggle('t1');

    expect(bridge.commands.at(-1)).toEqual(['unlikeTrack', 't1']);
    expect(library.isLiked('t1')).toBe(false);
    expect(library.summary?.likedCount).toBe(0);
  });

  it('shows what another view changed', async () => {
    const { bridge, library } = setUp();
    await library.connect();

    bridge.emitLikes({ revision: 1, trackId: 't9', liked: true, likedCount: 1 });

    expect(library.isLiked('t9')).toBe(true);
  });

  it('drops an event older than one it has seen', async () => {
    const { bridge, library } = setUp();
    await library.connect();
    bridge.emitLikes({ revision: 4, trackId: 't1', liked: false, likedCount: 0 });

    bridge.emitLikes({ revision: 3, trackId: 't1', liked: true, likedCount: 1 });

    expect(library.isLiked('t1')).toBe(false);
    expect(library.summary?.likedCount).toBe(0);
  });

  it('counts the songs played from the history event', async () => {
    const { bridge, library } = setUp();
    await library.connect();

    bridge.emitHistory({ revision: 1, playedCount: 4 });

    expect(library.summary?.playedCount).toBe(4);
  });

  it('shows why the library cannot be used', async () => {
    const { bridge, library } = setUp();
    bridge.problem = 'the library was made by a newer Lumen';

    await library.connect();

    expect(library.summary?.problem).toBe('the library was made by a newer Lumen');
  });

  it('plays a list of the library through Rust, from one of its rows', async () => {
    const { bridge, library } = setUp();

    await library.play({ kind: 'recent' }, 4, tracks()[0].id);

    expect(bridge.commands).toEqual([['playList', { kind: 'recent' }, 4, 't1']]);
  });

  it('passes a chosen source on to Rust', async () => {
    const { bridge, library } = setUp();

    await library.play({ kind: 'liked' }, 0, tracks()[0].id, 'spotify');

    expect(bridge.commands).toEqual([['playList', { kind: 'liked' }, 0, 't1', 'spotify']]);
  });

  it('says why a command was refused', async () => {
    const { bridge, library } = setUp();
    bridge.failCommands = 'the library was made by a newer Lumen';

    await library.toggle('t1');

    expect(library.error).toBe('the library was made by a newer Lumen');
  });

  it('stops listening when told to', async () => {
    const { bridge, library } = setUp();

    const stop = await library.connect();
    stop();

    expect(bridge.libraryListeners).toBe(0);
  });

  it('deduplicates concurrent watch calls and ignores stale getLikedIds after a like event', async () => {
    const { bridge, library } = setUp();
    await library.connect();
    const pending = deferred<string[]>();
    bridge.getLikedIds = async (ids) => {
      bridge.likedAsked.push(ids);
      return pending.promise;
    };

    const first = library.watch(['t1', 't2']);
    const second = library.watch(['t1', 't2', 't3']);
    // Only 't3' is asked in the second call; 't1' and 't2' are already in flight.
    expect(bridge.likedAsked).toEqual([['t1', 't2'], ['t3']]);

    // User unlikes t1 before the stale getLikedIds resolves with ['t1'].
    bridge.emitLikes({ revision: 1, trackId: 't1', liked: false, likedCount: 0 });
    pending.resolve(['t1', 't2']);
    await Promise.all([first, second]);

    expect(library.isLiked('t1')).toBe(false);
    expect(library.isLiked('t2')).toBe(true);
  });

  it('bounds the known-likes cache instead of growing unboundedly', async () => {
    const { bridge, library } = setUp();
    await library.connect();

    const batch = Array.from({ length: MAX_KNOWN_LIKES + 50 }, (_, index) => `id-${index}`);
    await library.watch(batch);
    expect(bridge.likedAsked).toHaveLength(1);

    // The oldest entry was evicted, so watching it again queries Rust.
    await library.watch(['id-0']);
    expect(bridge.likedAsked).toHaveLength(2);
    expect(bridge.likedAsked[1]).toEqual(['id-0']);
  });
});
