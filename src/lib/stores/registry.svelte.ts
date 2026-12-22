import type { FailureState } from '../errors';
import type { Bridge } from '../ipc';
import type { UpdateReport } from '../libraryUpdate';
import { AboutStore } from './about.svelte';
import { AccountStore } from './account.svelte';
import { AppStore } from './app.svelte';
import { AudioSettingsStore } from './audioSettings.svelte';
import { BackupsStore } from './backups.svelte';
import { CatalogStore } from './catalog.svelte';
import { LibraryStore } from './library.svelte';
import { LogsStore } from './logs.svelte';
import { MiniPlayerStore } from './miniPlayer.svelte';
import { WindowControlsStore } from './windowControls.svelte';
import { PanelsStore } from './panels.svelte';
import { PlayerStore } from './player.svelte';
import { PlaylistsStore } from './playlists.svelte';
import { QueueStore } from './queue.svelte';
import { ReleaseStore } from './release.svelte';
import { SoundcloudStore } from './soundcloud.svelte';
import { SoundcloudImportStore } from './soundcloudImport.svelte';
import { SpotifyStore } from './spotify.svelte';
import { SpotifyPlaybackStore } from './spotifyPlayback.svelte';
import { TrayStore } from './tray.svelte';
import { UpdatesStore } from './updates.svelte';
import { YoutubeStore } from './youtube.svelte';
import { YoutubeImportStore } from './youtubeImport.svelte';

/** Every store owned by the application shell. */
export interface AppStores {
  about: AboutStore;
  store: AppStore;
  audioSettings: AudioSettingsStore;
  catalog: CatalogStore;
  library: LibraryStore;
  player: PlayerStore;
  playlists: PlaylistsStore;
  queue: QueueStore;
  account: AccountStore;
  youtube: YoutubeStore;
  soundcloud: SoundcloudStore;
  spotify: SpotifyStore;
  spotifyAccount: SpotifyPlaybackStore;
  soundcloudImport: SoundcloudImportStore;
  youtubeImport: YoutubeImportStore;
  updates: UpdatesStore;
  tray: TrayStore;
  backups: BackupsStore;
  logs: LogsStore;
  release: ReleaseStore;
  panels: PanelsStore;
  mini: MiniPlayerStore;
  windowControls: WindowControlsStore;
}

/** Creates the canonical set of application stores wired to `bridge`, with optional overrides. */
export function createAppStores(bridge: Bridge, overrides: Partial<AppStores> = {}): AppStores {
  return {
    about: overrides.about ?? new AboutStore(bridge),
    store: overrides.store ?? new AppStore(bridge),
    audioSettings: overrides.audioSettings ?? new AudioSettingsStore(bridge),
    catalog: overrides.catalog ?? new CatalogStore(bridge),
    library: overrides.library ?? new LibraryStore(bridge),
    player: overrides.player ?? new PlayerStore(bridge),
    playlists: overrides.playlists ?? new PlaylistsStore(bridge),
    queue: overrides.queue ?? new QueueStore(bridge),
    account: overrides.account ?? new AccountStore(bridge),
    youtube: overrides.youtube ?? new YoutubeStore(bridge),
    soundcloud: overrides.soundcloud ?? new SoundcloudStore(bridge),
    spotify: overrides.spotify ?? new SpotifyStore(bridge),
    spotifyAccount: overrides.spotifyAccount ?? new SpotifyPlaybackStore(bridge),
    soundcloudImport: overrides.soundcloudImport ?? new SoundcloudImportStore(bridge),
    youtubeImport: overrides.youtubeImport ?? new YoutubeImportStore(bridge),
    updates: overrides.updates ?? new UpdatesStore(bridge),
    tray: overrides.tray ?? new TrayStore(bridge),
    backups: overrides.backups ?? new BackupsStore(bridge),
    logs: overrides.logs ?? new LogsStore(bridge),
    release: overrides.release ?? new ReleaseStore(bridge),
    panels: overrides.panels ?? new PanelsStore(bridge),
    mini: overrides.mini ?? new MiniPlayerStore(bridge),
    windowControls: overrides.windowControls ?? new WindowControlsStore(bridge),
  };
}

/** The stores whose failures surface in the top error banner. */
export function failableStores(stores: AppStores): FailureState[] {
  return [
    stores.store,
    stores.audioSettings,
    stores.catalog,
    stores.library,
    stores.player,
    stores.playlists,
    stores.queue,
    stores.account,
    stores.youtube,
    stores.soundcloud,
    stores.spotifyAccount,
    stores.updates,
    stores.logs,
    stores.about,
    stores.release,
    stores.panels,
    stores.mini,
    stores.windowControls,
  ];
}

/** Connects all live app stores and returns a cleanup callback for unmount. */
export function connectAppStores(stores: AppStores, updateReport: UpdateReport): () => void {
  stores.youtubeImport.onstatus = (status) => updateReport.see('youtube', status);
  stores.soundcloudImport.onstatus = (status) => updateReport.see('soundcloud', status);
  stores.spotify.onstatus = (status) => updateReport.see('spotify', status);

  let disconnected = false;
  const connections = [
    stores.store.connect(),
    stores.audioSettings.connect(),
    // Home is asked for as soon as its changes are heard, not when its page is there.
    stores.catalog.connect().then((disconnect) => {
      if (!disconnected) stores.catalog.prefetchHome();
      return disconnect;
    }),
    stores.library.connect(),
    stores.playlists.connect(),
    stores.player.connect(),
    stores.account.connect(),
    stores.youtube.connect(),
    stores.soundcloud.connect(),
    stores.spotify.connect(),
    stores.spotifyAccount.connect(),
    stores.soundcloudImport.connect(),
    stores.youtubeImport.connect(),
    stores.release.connect(),
    stores.panels.connect(),
    stores.mini.connect(),
    stores.windowControls.connect(),
    stores.backups.connect({
      say: (message) => stores.player.say(message),
      warn: (message) => stores.player.warn(message),
    }),
  ];

  return () => {
    disconnected = true;
    for (const connection of connections) void connection.then((disconnect) => disconnect());
  };
}
