import { describe, expect, it } from 'vitest';
import { deferred, fakeBridge } from '../testing';
import { LibraryStore, MAX_KNOWN_LIKES } from './library.svelte';

describe('LibraryStore stress', () => {
  it('deduplicates 10 overlapping watch() calls and never resurrects unliked tracks', async () => {
    const bridge = fakeBridge();
    // Tracks t-0 .. t-19 start liked in Rust.
    const allIds = Array.from({ length: 20 }, (_, i) => `t-${i}`);
    bridge.likedIds = [...allIds];

    const pending: Array<{ ids: string[]; gate: ReturnType<typeof deferred<string[]>> }> = [];
    bridge.getLikedIds = (ids) => {
      bridge.likedAsked.push(ids);
      const gate = deferred<string[]>();
      pending.push({ ids, gate });
      return gate.promise;
    };

    const store = new LibraryStore(bridge);
    const disconnect = await store.connect();

    // Fire 10 overlapping watch() calls with heavily intersecting track IDs.
    const calls: Promise<void>[] = [];
    for (let i = 0; i < 10; i += 1) {
      const slice = allIds.slice(i, i + 10);
      calls.push(store.watch(slice));
    }

    // Zero duplicate IPC requests for in-flight IDs.
    const askedCounts = new Map<string, number>();
    for (const batch of bridge.likedAsked) {
      for (const id of batch) {
        askedCounts.set(id, (askedCounts.get(id) ?? 0) + 1);
      }
    }
    for (const [, count] of askedCounts) {
      expect(count).toBe(1);
    }

    // While all getLikedIds calls are still in flight, interleave unlike events for even tracks.
    const unliked = new Set<string>();
    let rev = 1;
    for (let i = 0; i < 20; i += 2) {
      const id = `t-${i}`;
      unliked.add(id);
      bridge.emitLikes({
        revision: rev++,
        trackId: id,
        liked: false,
        likedCount: allIds.length - unliked.size,
      });
    }

    // Now resolve the stale getLikedIds responses saying ALL queried IDs were liked.
    for (const { ids, gate } of pending) {
      gate.resolve(ids);
    }
    await Promise.all(calls);

    // Final isLiked() must match the latest revision: even tracks stay unliked, odd tracks liked.
    for (let i = 0; i < 19; i += 1) {
      const id = `t-${i}`;
      expect(store.isLiked(id)).toBe(!unliked.has(id));
    }

    disconnect();
  });

  it('bounds the known-likes cache after 10,000 unique track IDs', async () => {
    const bridge = fakeBridge();
    bridge.likedIds = ['t-0', 't-9999'];

    const store = new LibraryStore(bridge);
    const disconnect = await store.connect();

    const total = 10_000;
    const batchSize = 250;
    for (let offset = 0; offset < total; offset += batchSize) {
      const batch = Array.from({ length: batchSize }, (_, i) => `t-${offset + i}`);
      await store.watch(batch);
    }

    const asksBefore = bridge.likedAsked.length;

    // The newest IDs (within MAX_KNOWN_LIKES) remain cached and trigger zero IPC.
    await store.watch([`t-${total - 1}`, `t-${total - MAX_KNOWN_LIKES + 1}`]);
    expect(bridge.likedAsked.length).toBe(asksBefore);

    // The oldest IDs (beyond MAX_KNOWN_LIKES) were evicted and must be re-queried.
    await store.watch(['t-0', 't-10']);
    expect(bridge.likedAsked.length).toBe(asksBefore + 1);
    expect(bridge.likedAsked.at(-1)).toEqual(['t-0', 't-10']);

    disconnect();
  });
});
