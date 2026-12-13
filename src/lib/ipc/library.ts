import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  Bridge,
  AccountStatus,
  AvailableUpdate,
  AboutInfo,
  Candidate,
  DisconnectFailure,
  HistoryChanged,
  LibrarySummary,
  LikesChanged,
  Matching,
  PlaylistSummary,
  PlaylistsChanged,
  ReviewSlice,
  ServiceStatus,
  SoundcloudImport,
  YoutubeImport,
  SoundcloudStatus,
  SpotifyImport,
  SpotifyPlayback,
  TrackSlice,
} from './core';

/** Must match the names in src-tauri/src/ipc/library.rs. */
const LIKES_CHANGED = 'likes-changed';
const HISTORY_CHANGED = 'history-changed';
/** Must match the name in src-tauri/src/ipc/backups.rs. */
const BACKUP_FAILED = 'library-backup-failed';
/** Must match the name in src-tauri/src/ipc/release.rs. */
const UPDATE_AVAILABLE = 'update-available';
/** Must match the name in src-tauri/src/ipc/playlists.rs. */
const PLAYLISTS_CHANGED = 'playlists-changed';
/** Must match the names in src-tauri/src/ipc/account.rs. */
const ACCOUNT_CHANGED = 'account-changed';
const SIGN_IN_FAILED = 'sign-in-failed';
/** Must match the name in src-tauri/src/ipc/youtube.rs. */
const YOUTUBE_STATUS_CHANGED = 'youtube-status-changed';
/** Must match the name in src-tauri/src/ipc/soundcloud.rs. */
const SOUNDCLOUD_CHANGED = 'soundcloud-changed';
/** Must match the name in src-tauri/src/ipc/soundcloud.rs. */
const SOUNDCLOUD_IMPORT_CHANGED = 'soundcloud-import-changed';
/** Must match the name in src-tauri/src/ipc/youtube_import.rs. */
const YOUTUBE_IMPORT_CHANGED = 'youtube-import-changed';
/** Must match the name in src-tauri/src/ipc/spotify.rs. */
const SPOTIFY_IMPORT_CHANGED = 'spotify-import-changed';
/** Must match the name in src-tauri/src/ipc/spotify_playback.rs. */
const SPOTIFY_PLAYBACK_CHANGED = 'spotify-playback-changed';
/** Must match the name in src-tauri/src/ipc/spotify_player.rs. */
const SPOTIFY_WEB_PLAYBACK_CHANGED = 'spotify-web-playback-changed';
/** Must match the name in src-tauri/src/ipc/matching.rs. */
const MATCHING_CHANGED = 'matching-changed';

export const libraryBridge: Pick<Bridge, 'getLibrarySummary' | 'likeTrack' | 'unlikeTrack' | 'getLikedIds' | 'getLikedSlice' | 'getRecentSlice' | 'playList' | 'onLikesChanged' | 'onHistoryChanged' | 'getPlaylists' | 'getArtworkColor' | 'getPlaylistSlice' | 'createPlaylist' | 'renamePlaylist' | 'deletePlaylist' | 'addToPlaylist' | 'removeFromPlaylist' | 'onPlaylistsChanged' | 'getAccountStatus' | 'signIn' | 'disconnect' | 'disconnectAllServices' | 'onAccountChanged' | 'onSignInFailed' | 'getYoutubeStatus' | 'resumeYoutube' | 'getAboutInfo' | 'getDiagnostics' | 'openLicensesFolder' | 'getYtdlpAutoUpdate' | 'setYtdlpAutoUpdate' | 'getCloseToTray' | 'setCloseToTray' | 'backUpLibrary' | 'openBackupsFolder' | 'takeBackupProblem' | 'onBackupFailed' | 'openLogsFolder' | 'getAvailableUpdate' | 'onUpdateAvailable' | 'openReleasePage' | 'onYoutubeStatusChanged' | 'getSoundcloudStatus' | 'connectSoundcloud' | 'disconnectSoundcloud' | 'checkSoundcloud' | 'resumeSoundcloud' | 'onSoundcloudChanged' | 'getSoundcloudImport' | 'getSoundcloudSlice' | 'importFromSoundcloud' | 'updateFromSoundcloud' | 'cancelSoundcloudImport' | 'onSoundcloudImportChanged' | 'getYoutubeImport' | 'getYoutubeSlice' | 'importFromYoutube' | 'updateFromYoutube' | 'cancelYoutubeImport' | 'onYoutubeImportChanged' | 'getSpotifyPlayback' | 'getSpotifyWebPlayback' | 'setSpotifyWebPlayback' | 'onSpotifyWebPlaybackChanged' | 'connectSpotifyPlayback' | 'disconnectSpotifyPlayback' | 'onSpotifyPlaybackChanged' | 'getSpotifyImport' | 'getSpotifySlice' | 'importFromSpotify' | 'updateFromSpotify' | 'cancelSpotifyImport' | 'onSpotifyImportChanged' | 'getMatching' | 'resumeMatching' | 'onMatchingChanged' | 'getReviewSlice' | 'playMatch' | 'acceptMatch' | 'searchReplacements' | 'replaceMatch' | 'keepSpotifyMatch' | 'playSpotifyMatch'> = {
  getLibrarySummary: () => invoke<LibrarySummary>('get_library_summary'),
  likeTrack: (trackId) => invoke('like_track', { trackId }),
  unlikeTrack: (trackId) => invoke('unlike_track', { trackId }),
  getLikedIds: (trackIds) => invoke<string[]>('get_liked_ids', { trackIds }),
  getLikedSlice: (offset, limit) => invoke<TrackSlice>('get_liked_slice', { offset, limit }),
  getRecentSlice: (offset, limit) => invoke<TrackSlice>('get_recent_slice', { offset, limit }),
  playList: (list, position, trackId, source) =>
    invoke('play_list', { list, position, trackId, source }),
  onLikesChanged: (handler) =>
    listen<LikesChanged>(LIKES_CHANGED, (event) => handler(event.payload)),
  onHistoryChanged: (handler) =>
    listen<HistoryChanged>(HISTORY_CHANGED, (event) => handler(event.payload)),
  getPlaylists: () => invoke<PlaylistsChanged>('get_playlists'),
  getArtworkColor: (trackId) => invoke<string | null>('get_artwork_color', { trackId }),
  getPlaylistSlice: (id, offset, limit) =>
    invoke<TrackSlice>('get_playlist_slice', { id, offset, limit }),
  createPlaylist: (name) => invoke<PlaylistSummary>('create_playlist', { name }),
  renamePlaylist: (id, name) => invoke('rename_playlist', { id, name }),
  deletePlaylist: (id) => invoke('delete_playlist', { id }),
  addToPlaylist: (id, trackId) => invoke('add_to_playlist', { id, trackId }),
  removeFromPlaylist: (id, position, trackId) =>
    invoke('remove_from_playlist', { id, position, trackId }),
  onPlaylistsChanged: (handler) =>
    listen<PlaylistsChanged>(PLAYLISTS_CHANGED, (event) => handler(event.payload)),
  getAccountStatus: () => invoke<AccountStatus>('get_account_status'),
  signIn: () => invoke('sign_in'),
  disconnect: () => invoke('disconnect'),
  disconnectAllServices: () => invoke<DisconnectFailure[]>('disconnect_all_services'),
  onAccountChanged: (handler) =>
    listen<AccountStatus>(ACCOUNT_CHANGED, (event) => handler(event.payload)),
  onSignInFailed: (handler) =>
    listen<string>(SIGN_IN_FAILED, (event) => handler(event.payload)),
  getYoutubeStatus: () => invoke<ServiceStatus>('get_youtube_status'),
  resumeYoutube: () => invoke('resume_youtube'),
  getAboutInfo: () => invoke<AboutInfo>('get_about_info'),
  getDiagnostics: () => invoke<string>('get_diagnostics'),
  openLicensesFolder: () => invoke('open_licenses_folder'),
  getYtdlpAutoUpdate: () => invoke<boolean>('get_ytdlp_auto_update'),
  setYtdlpAutoUpdate: (enabled) => invoke<boolean>('set_ytdlp_auto_update', { enabled }),
  getCloseToTray: () => invoke<boolean>('get_close_to_tray'),
  setCloseToTray: (enabled) => invoke<boolean>('set_close_to_tray', { enabled }),
  backUpLibrary: () => invoke<string>('back_up_library'),
  openBackupsFolder: () => invoke('open_backups_folder'),
  takeBackupProblem: () => invoke<string | null>('take_backup_problem'),
  onBackupFailed: (handler) => listen<string>(BACKUP_FAILED, (event) => handler(event.payload)),
  openLogsFolder: () => invoke('open_logs_folder'),
  getAvailableUpdate: () => invoke<AvailableUpdate | null>('get_available_update'),
  onUpdateAvailable: (handler) =>
    listen<AvailableUpdate>(UPDATE_AVAILABLE, (event) => handler(event.payload)),
  openReleasePage: () => invoke('open_release_page'),
  onYoutubeStatusChanged: (handler) =>
    listen<ServiceStatus>(YOUTUBE_STATUS_CHANGED, (event) => handler(event.payload)),
  getSoundcloudStatus: () => invoke<SoundcloudStatus>('get_soundcloud_status'),
  connectSoundcloud: () => invoke('connect_soundcloud'),
  disconnectSoundcloud: () => invoke('disconnect_soundcloud'),
  checkSoundcloud: () => invoke('check_soundcloud'),
  resumeSoundcloud: () => invoke('resume_soundcloud'),
  onSoundcloudChanged: (handler) =>
    listen<SoundcloudStatus>(SOUNDCLOUD_CHANGED, (event) => handler(event.payload)),
  getSoundcloudImport: () => invoke<SoundcloudImport>('get_soundcloud_import'),
  getSoundcloudSlice: (offset, limit) =>
    invoke<TrackSlice>('get_soundcloud_slice', { offset, limit }),
  importFromSoundcloud: () => invoke('import_from_soundcloud'),
  updateFromSoundcloud: () => invoke('update_from_soundcloud'),
  cancelSoundcloudImport: () => invoke('cancel_soundcloud_import'),
  onSoundcloudImportChanged: (handler) =>
    listen<SoundcloudImport>(SOUNDCLOUD_IMPORT_CHANGED, (event) => handler(event.payload)),
  getYoutubeImport: () => invoke<YoutubeImport>('get_youtube_import'),
  getYoutubeSlice: (offset, limit) => invoke<TrackSlice>('get_youtube_slice', { offset, limit }),
  importFromYoutube: () => invoke('import_from_youtube'),
  updateFromYoutube: () => invoke('update_from_youtube'),
  cancelYoutubeImport: () => invoke('cancel_youtube_import'),
  onYoutubeImportChanged: (handler) =>
    listen<YoutubeImport>(YOUTUBE_IMPORT_CHANGED, (event) => handler(event.payload)),
  getSpotifyPlayback: () => invoke<SpotifyPlayback>('get_spotify_playback'),
  getSpotifyWebPlayback: () => invoke<boolean>('get_spotify_web_playback'),
  setSpotifyWebPlayback: (enabled) => invoke<boolean>('set_spotify_web_playback', { enabled }),
  onSpotifyWebPlaybackChanged: (handler) =>
    listen<boolean>(SPOTIFY_WEB_PLAYBACK_CHANGED, (event) => handler(event.payload)),
  connectSpotifyPlayback: () => invoke('connect_spotify_playback'),
  disconnectSpotifyPlayback: () => invoke('disconnect_spotify_playback'),
  onSpotifyPlaybackChanged: (handler) =>
    listen<SpotifyPlayback>(SPOTIFY_PLAYBACK_CHANGED, (event) => handler(event.payload)),
  getSpotifyImport: () => invoke<SpotifyImport>('get_spotify_import'),
  getSpotifySlice: (offset, limit) =>
    invoke<TrackSlice>('get_spotify_slice', { offset, limit }),
  importFromSpotify: () => invoke('import_from_spotify'),
  updateFromSpotify: () => invoke('update_from_spotify'),
  cancelSpotifyImport: () => invoke('cancel_spotify_import'),
  onSpotifyImportChanged: (handler) =>
    listen<SpotifyImport>(SPOTIFY_IMPORT_CHANGED, (event) => handler(event.payload)),
  getMatching: () => invoke<Matching>('get_matching'),
  resumeMatching: () => invoke('resume_matching'),
  onMatchingChanged: (handler) =>
    listen<Matching>(MATCHING_CHANGED, (event) => handler(event.payload)),
  getReviewSlice: (offset, limit) =>
    invoke<ReviewSlice>('get_review_slice', { offset, limit }),
  playMatch: (trackId, video) => invoke('play_match', { trackId, video }),
  acceptMatch: (trackId, video) => invoke('accept_match', { trackId, video }),
  searchReplacements: (query) => invoke<Candidate[]>('search_replacements', { query }),
  replaceMatch: (trackId, video) => invoke('replace_match', { trackId, video }),
  keepSpotifyMatch: (trackId) => invoke('keep_spotify_match', { trackId }),
  playSpotifyMatch: (trackId) => invoke('play_spotify_match', { trackId }),
};
