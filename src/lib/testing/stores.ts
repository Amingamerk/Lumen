// App stores factory helper
import type { Bridge } from '../ipc';
import { AboutStore } from '../stores/about.svelte';
import { AccountStore } from '../stores/account.svelte';
import { AppStore } from '../stores/app.svelte';
import { CatalogStore } from '../stores/catalog.svelte';
import { LibraryStore } from '../stores/library.svelte';
import { PanelsStore } from '../stores/panels.svelte';
import { MiniPlayerStore } from '../stores/miniPlayer.svelte';
import { PlayerStore } from '../stores/player.svelte';
import { PlaylistsStore } from '../stores/playlists.svelte';
import { QueueStore } from '../stores/queue.svelte';
import { SoundcloudStore } from '../stores/soundcloud.svelte';
import { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
import { SpotifyStore } from '../stores/spotify.svelte';
import { SpotifyPlaybackStore } from '../stores/spotifyPlayback.svelte';
import { BackupsStore } from '../stores/backups.svelte';
import { UpdatesStore } from '../stores/updates.svelte';
import { ReleaseStore } from '../stores/release.svelte';
import { TrayStore } from '../stores/tray.svelte';
import { YoutubeStore } from '../stores/youtube.svelte';
import { YoutubeImportStore } from '../stores/youtubeImport.svelte';

/** Every store the app takes, mirroring the same fake. */
export function appStores(bridge: Bridge) {
  return {
    about: new AboutStore(bridge),
    store: new AppStore(bridge),
    catalog: new CatalogStore(bridge),
    library: new LibraryStore(bridge),
    player: new PlayerStore(bridge),
    playlists: new PlaylistsStore(bridge),
    queue: new QueueStore(bridge),
    account: new AccountStore(bridge),
    youtube: new YoutubeStore(bridge),
    soundcloud: new SoundcloudStore(bridge),
    spotify: new SpotifyStore(bridge),
    spotifyAccount: new SpotifyPlaybackStore(bridge),
    soundcloudImport: new SoundcloudImportStore(bridge),
    youtubeImport: new YoutubeImportStore(bridge),
    updates: new UpdatesStore(bridge),
    tray: new TrayStore(bridge),
    backups: new BackupsStore(bridge),
    release: new ReleaseStore(bridge),
    panels: new PanelsStore(bridge),
    mini: new MiniPlayerStore(bridge),
  };
}
