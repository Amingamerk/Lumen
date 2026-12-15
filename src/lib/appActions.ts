import type { QueuePlacement } from './ipc';
import type { AboutStore } from './stores/about.svelte';
import type { AccountStore } from './stores/account.svelte';
import type { AppStore } from './stores/app.svelte';
import type { BackupsStore } from './stores/backups.svelte';
import type { CatalogStore } from './stores/catalog.svelte';
import type { LibraryStore } from './stores/library.svelte';
import type { LogsStore } from './stores/logs.svelte';
import type { PanelsStore } from './stores/panels.svelte';
import type { MiniPlayerStore } from './stores/miniPlayer.svelte';
import type { PlayerStore } from './stores/player.svelte';
import type { PlaylistsStore } from './stores/playlists.svelte';
import type { QueueStore } from './stores/queue.svelte';
import type { ReleaseStore } from './stores/release.svelte';
import type { SoundcloudStore } from './stores/soundcloud.svelte';
import type { SoundcloudImportStore } from './stores/soundcloudImport.svelte';
import type { YoutubeImportStore } from './stores/youtubeImport.svelte';
import type { SpotifyStore } from './stores/spotify.svelte';
import type { SpotifyPlaybackStore } from './stores/spotifyPlayback.svelte';
import type { TrayStore } from './stores/tray.svelte';
import type { UpdatesStore } from './stores/updates.svelte';
import type { YoutubeStore } from './stores/youtube.svelte';

export interface AppProps {
  about?: AboutStore;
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
  youtubeImport?: YoutubeImportStore;
  updates?: UpdatesStore;
  tray?: TrayStore;
  backups?: BackupsStore;
  logs?: LogsStore;
  release?: ReleaseStore;
  panels?: PanelsStore;
  mini?: MiniPlayerStore;
}

export function createAppActions(
  getPlayer: () => PlayerStore,
  getPlaylists: () => PlaylistsStore,
  getStore: () => AppStore,
) {
  async function queueTrack(trackId: string, placement: QueuePlacement, title: string) {
    const player = getPlayer();
    const queued = await player.queueTrack(trackId, placement);
    if (!queued) return;
    player.say(placement === 'next' ? `${title} will play next` : `Added ${title} to the queue`);
  }

  /** Rust decides whether the playlist exists. */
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
