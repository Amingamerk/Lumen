import type { QueuePlacement, TrackRow, Unliked } from './ipc';
import type { AppStore } from './stores/app.svelte';
import type { LibraryStore } from './stores/library.svelte';
import type { PlayerStore } from './stores/player.svelte';
import type { PlaylistsStore } from './stores/playlists.svelte';
import type { AppStores } from './stores/registry.svelte';

export type AppProps = Partial<AppStores>;

export function createAppActions(
  getPlayer: () => PlayerStore,
  getPlaylists: () => PlaylistsStore,
  getStore: () => AppStore,
  getLibrary: () => LibraryStore,
) {
  async function queueTrack(trackId: string, placement: QueuePlacement, title: string) {
    const player = getPlayer();
    const queued = await player.queueTrack(trackId, placement);
    if (!queued) return;
    player.say(placement === 'next' ? `${title} will play next` : `Added ${title} to the queue`);
  }

  /** Rust decides whether the playlist exists. */
  const openPlaylist = (id: string) => void getStore().navigate({ view: 'playlist', id });

  /** Makes a playlist, then opens it. Says why it could not be made, or `null`. */
  async function createAndOpen(name: string): Promise<string | null> {
    const playlists = getPlaylists();
    // A second try that fails alike is a new message, so it is read out again.
    playlists.error = null;
    const made = await playlists.create(name);
    if (!made) return playlists.error;
    openPlaylist(made.id);
    return null;
  }

  /** Makes a playlist for the song being chosen for, and puts it in. */
  async function createAndAdd(name: string) {
    const playlists = getPlaylists();
    const player = getPlayer();
    const picking = playlists.picking;
    const made = await playlists.create(name);
    if (!made) return;
    if (picking && (await playlists.add(made.id, picking.trackId))) {
      player.say(`Added ${picking.title} to ${made.name}`);
    }
    playlists.stopChoosing();
  }

  /** Whether it was saved; if not, the reason is on the playlists store. */
  async function saveQueue(name: string): Promise<boolean> {
    const made = await getPlaylists().saveQueue(name);
    if (made) getPlayer().say(`Saved the queue as “${made.name}”`);
    return made !== null;
  }

  async function undoRemoval(removal: number) {
    const playlists = getPlaylists();
    if (await playlists.undoRemoval(removal)) return;
    const reason = playlists.error;
    // Said by the notice, which the mini player shows too, and not by the sidebar as well.
    playlists.error = null;
    if (reason) getPlayer().warn(reason);
  }

  /** Takes a song out of a playlist, and offers to put it back. */
  async function removeEntry(playlistId: string, position: number, track: TrackRow) {
    const playlists = getPlaylists();
    const removal = await playlists.removeEntry(playlistId, position, track.id);
    if (removal === null) return;
    const name = playlists.find(playlistId)?.name ?? 'the playlist';
    getPlayer().offer(`Removed ${track.title} from ${name}`, {
      label: 'Undo',
      run: () => void undoRemoval(removal),
    });
  }

  async function undoUnlike(removal: number) {
    const library = getLibrary();
    if (await library.undoUnlike(removal)) return;
    const reason = library.error;
    library.error = null;
    if (reason) getPlayer().warn(reason);
  }

  /** Offers to put back a like just taken away. */
  function offerLikeBack({ removal, title }: Unliked) {
    getPlayer().offer(`Removed ${title} from Liked songs`, {
      label: 'Undo',
      run: () => void undoUnlike(removal),
    });
  }

  async function addTo(playlistId: string) {
    const playlists = getPlaylists();
    const player = getPlayer();
    const picking = playlists.picking;
    if (picking && (await playlists.add(playlistId, picking.trackId))) {
      const name = playlists.playlists?.find((playlist) => playlist.id === playlistId)?.name;
      player.say(name ? `Added ${picking.title} to ${name}` : `Added ${picking.title} to a playlist`);
    }
    playlists.stopChoosing();
  }

  return {
    queueTrack,
    openPlaylist,
    createAndOpen,
    createAndAdd,
    addTo,
    saveQueue,
    removeEntry,
    offerLikeBack,
  };
}
