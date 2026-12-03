import type { QueuePlacement } from '../lib/ipc';
import type { AppStore } from '../lib/stores/app.svelte';
import type { CatalogStore } from '../lib/stores/catalog.svelte';
import type { LibraryStore } from '../lib/stores/library.svelte';
import type { PlayerStore } from '../lib/stores/player.svelte';
import type { PlaylistsStore } from '../lib/stores/playlists.svelte';
import type { QueueStore } from '../lib/stores/queue.svelte';
import type { AccountStore } from '../lib/stores/account.svelte';
import type { YoutubeStore } from '../lib/stores/youtube.svelte';
import type { SoundcloudStore } from '../lib/stores/soundcloud.svelte';
import type { SpotifyStore } from '../lib/stores/spotify.svelte';
import type { SpotifyPlaybackStore } from '../lib/stores/spotifyPlayback.svelte';
import type { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';

export interface AppProps {
  store?: AppStore;
  catalog?: CatalogStore;
  library?: LibraryStore;
  player?: PlayerStore;
  playlists?: PlaylistsStore;
  queue?: QueueStore;
  account?: AccountStore;
  youtube?: YoutubeStore;
  soundcloud?: SoundcloudStore;
  spotify?: SpotifyStore;
  spotifyAccount?: SpotifyPlaybackStore;
  soundcloudImport?: SoundcloudImportStore;
}

export function createAppActions(
  getPlayer: () => PlayerStore,
  getPlaylists: () => PlaylistsStore,
  getStore: () => AppStore,
) {
  /** Rust decides whether the playlist exists. */
  async function queueTrack(trackId: string, placement: QueuePlacement, title: string) {
    const player = getPlayer();
    const queued = await player.queueTrack(trackId, placement);
    if (!queued) return;
    player.say(placement === 'next' ? `${title} will play next` : `Added ${title} to the queue`);
  }
  const openPlaylist = (id: string) => void getStore().navigate({ view: 'playlist', id });

  /** Makes a playlist, then opens it. */
  async function createAndOpen(name: string) {
    const made = await getPlaylists().create(name);
    if (made) openPlaylist(made.id);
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
  };
}
