import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(),
}));

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { tauriBridge, type Bridge } from './ipc';

const mockedInvoke = vi.mocked(invoke);
const mockedListen = vi.mocked(listen);

beforeEach(() => {
  mockedInvoke.mockReset();
  mockedListen.mockReset();
  mockedListen.mockResolvedValue(() => {});
});

type InvokeCase = [
  string,
  keyof Bridge,
  unknown[],
  string,
  unknown[] | undefined,
  unknown?,
];

const invokeCases: InvokeCase[] = [
  ['getAppState', 'getAppState', [], 'get_app_state', undefined, { navigation: {} }],
  ['navigate', 'navigate', [{ view: 'home' }], 'navigate', [{ route: { view: 'home' } }]],
  [
    'getHome',
    'getHome',
    ['soundcloud'],
    'get_home',
    [{ source: 'soundcloud' }],
    { source: 'soundcloud', quick: [], recent: [], liked: [], playlists: [] },
  ],
  [
    'getHomeRecs',
    'getHomeRecs',
    [],
    'get_home_recs',
    undefined,
    { because: null, more: [], rediscover: [] },
  ],
  ['getSearch', 'getSearch', [], 'get_search', undefined, { query: '' }],
  [
    'submitSearch',
    'submitSearch',
    ['miles', 'youtube'],
    'submit_search',
    [{ query: 'miles', filter: 'youtube' }],
  ],
  ['setSearchFilter', 'setSearchFilter', ['all'], 'set_search_filter', [{ filter: 'all' }]],
  ['setSearchKind', 'setSearchKind', ['songs'], 'set_search_kind', [{ kind: 'songs' }]],
  ['getHitPage', 'getHitPage', ['hit-1', true], 'get_hit_page', [{ id: 'hit-1', retry: true }], { hit: {} }],
  ['getPlayerState', 'getPlayerState', [], 'get_player_state', undefined, { status: 'idle' }],
  ['getQueue', 'getQueue', [10, 20], 'get_queue', [{ offset: 10, limit: 20 }], { items: [] }],
  [
    'getQueueHistory',
    'getQueueHistory',
    [0, 50],
    'get_queue_history',
    [{ offset: 0, limit: 50 }],
    { items: [] },
  ],
  ['playSearchResult', 'playSearchResult', ['track-1'], 'play_search_result', [{ trackId: 'track-1' }]],
  [
    'playHitPage',
    'playHitPage',
    ['hit-1', 3, 'track-1'],
    'play_hit_page',
    [{ id: 'hit-1', position: 3, trackId: 'track-1' }],
  ],
  [
    'playHitPage',
    'playHitPage',
    ['hit-1', 0, 'track-1', 'soundcloud', 'Blue Moon'],
    'play_hit_page',
    [{ id: 'hit-1', position: 0, trackId: 'track-1', source: 'soundcloud', album: 'Blue Moon' }],
  ],
  ['togglePlay', 'togglePlay', [], 'toggle_play', undefined],
  ['switchSource', 'switchSource', ['spotify'], 'switch_source', [{ source: 'spotify' }]],
  ['nextTrack', 'nextTrack', [], 'next_track', undefined],
  ['previousTrack', 'previousTrack', [], 'previous_track', undefined],
  ['seek', 'seek', [1200], 'seek', [{ positionMs: 1200 }]],
  ['seekBy', 'seekBy', [-5000], 'seek_by', [{ deltaMs: -5000 }]],
  ['setVolume', 'setVolume', [42], 'set_volume', [{ volume: 42 }]],
  ['changeVolume', 'changeVolume', [5], 'change_volume', [{ delta: 5 }]],
  ['moveQueueEntry', 'moveQueueEntry', [3, 7], 'move_queue_entry', [{ key: 3, before: 7 }]],
  ['moveQueueEntry', 'moveQueueEntry', [3, null], 'move_queue_entry', [{ key: 3, before: null }]],
  ['queueTrack', 'queueTrack', ['track-1', 'next'], 'queue_track', [{ trackId: 'track-1', placement: 'next' }]],
  ['startRadio', 'startRadio', ['track-1'], 'start_radio', [{ trackId: 'track-1' }], 'queued'],
  ['jumpToQueueEntry', 'jumpToQueueEntry', [9], 'jump_to_queue_entry', [{ key: 9 }]],
  ['removeQueueEntry', 'removeQueueEntry', [9], 'remove_queue_entry', [{ key: 9 }]],
  ['clearQueue', 'clearQueue', [], 'clear_queue', undefined],
  ['toggleShuffle', 'toggleShuffle', [], 'toggle_shuffle', undefined],
  ['cycleRepeat', 'cycleRepeat', [], 'cycle_repeat', undefined],
  ['toggleQueue', 'toggleQueue', [], 'toggle_queue', undefined],
  ['getLibrarySummary', 'getLibrarySummary', [], 'get_library_summary', undefined, { revision: 1 }],
  ['likeTrack', 'likeTrack', ['track-1'], 'like_track', [{ trackId: 'track-1' }]],
  ['unlikeTrack', 'unlikeTrack', ['track-1'], 'unlike_track', [{ trackId: 'track-1' }]],
  [
    'getLikedIds',
    'getLikedIds',
    [['a', 'b']],
    'get_liked_ids',
    [{ trackIds: ['a', 'b'] }],
    ['a'],
  ],
  ['getLikedSlice', 'getLikedSlice', [0, 25], 'get_liked_slice', [{ offset: 0, limit: 25 }], { tracks: [] }],
  ['getRecentSlice', 'getRecentSlice', [5, 10], 'get_recent_slice', [{ offset: 5, limit: 10 }], { tracks: [] }],
  [
    'playList',
    'playList',
    [{ kind: 'playlist', id: 'p1' }, 2, 'track-1', 'youtube'],
    'play_list',
    [{ list: { kind: 'playlist', id: 'p1' }, position: 2, trackId: 'track-1', source: 'youtube' }],
  ],
  [
    'playList',
    'playList',
    [{ kind: 'liked' }, 0, 'track-1'],
    'play_list',
    [{ list: { kind: 'liked' }, position: 0, trackId: 'track-1', source: undefined }],
  ],
  ['getPlaylists', 'getPlaylists', [], 'get_playlists', undefined, { revision: 0, playlists: [], changed: null }],
  ['getArtworkColor', 'getArtworkColor', ['track-1'], 'get_artwork_color', [{ trackId: 'track-1' }], '#3a5f8c'],
  [
    'getPlaylistSlice',
    'getPlaylistSlice',
    ['p1', 0, 50],
    'get_playlist_slice',
    [{ id: 'p1', offset: 0, limit: 50 }],
    { tracks: [] },
  ],
  [
    'findInPlaylist',
    'findInPlaylist',
    ['p1', 'harbor', 0, 50],
    'find_in_playlist',
    [{ id: 'p1', text: 'harbor', offset: 0, limit: 50 }],
    { tracks: [] },
  ],
  ['createPlaylist', 'createPlaylist', ['Road trip'], 'create_playlist', [{ name: 'Road trip' }], { id: 'p1' }],
  ['saveQueueAsPlaylist', 'saveQueueAsPlaylist', ['Tonight'], 'save_queue_as_playlist', [{ name: 'Tonight' }], { id: 'p1' }],
  ['renamePlaylist', 'renamePlaylist', ['p1', 'New name'], 'rename_playlist', [{ id: 'p1', name: 'New name' }]],
  ['deletePlaylist', 'deletePlaylist', ['p1'], 'delete_playlist', [{ id: 'p1' }]],
  ['pullPlaylistUpdates', 'pullPlaylistUpdates', ['p1'], 'pull_playlist_updates', [{ id: 'p1' }], { added: 2, signingIn: false }],
  ['addToPlaylist', 'addToPlaylist', ['p1', 'track-1'], 'add_to_playlist', [{ id: 'p1', trackId: 'track-1' }]],
  [
    'removeFromPlaylist',
    'removeFromPlaylist',
    ['p1', 3, 'track-1'],
    'remove_from_playlist',
    [{ id: 'p1', position: 3, trackId: 'track-1' }],
    7,
  ],
  ['undoUnlike', 'undoUnlike', [7], 'undo_unlike', [{ removal: 7 }]],
  ['undoClearQueue', 'undoClearQueue', [7], 'undo_clear_queue', [{ number: 7 }], true],
  ['undoPlaylistRemoval', 'undoPlaylistRemoval', [7], 'undo_playlist_removal', [{ removal: 7 }]],
  ['getAccountStatus', 'getAccountStatus', [], 'get_account_status', undefined, 'connected'],
  ['signIn', 'signIn', [], 'sign_in', undefined],
  ['disconnect', 'disconnect', [], 'disconnect', undefined],
  ['disconnectAllServices', 'disconnectAllServices', [], 'disconnect_all_services', undefined, []],
  ['getYoutubeStatus', 'getYoutubeStatus', [], 'get_youtube_status', undefined, { revision: 1 }],
  ['resumeYoutube', 'resumeYoutube', [], 'resume_youtube', undefined],
  ['getAvailableUpdate', 'getAvailableUpdate', [], 'get_available_update', undefined, { version: '1.1.0' }],
  ['openReleasePage', 'openReleasePage', [], 'open_release_page', undefined, undefined],
  ['getAboutInfo', 'getAboutInfo', [], 'get_about_info', undefined, { lumenVersion: '1.0.0' }],
  ['openLicensesFolder', 'openLicensesFolder', [], 'open_licenses_folder', undefined],
  ['getYtdlpAutoUpdate', 'getYtdlpAutoUpdate', [], 'get_ytdlp_auto_update', undefined, true],
  [
    'setYtdlpAutoUpdate',
    'setYtdlpAutoUpdate',
    [false],
    'set_ytdlp_auto_update',
    [{ enabled: false }],
    false,
  ],
  ['getAutoUpdateLibrary', 'getAutoUpdateLibrary', [], 'get_auto_update_library', undefined, true],
  [
    'setAutoUpdateLibrary',
    'setAutoUpdateLibrary',
    [false],
    'set_auto_update_library',
    [{ enabled: false }],
    false,
  ],
  ['getCloseToTray', 'getCloseToTray', [], 'get_close_to_tray', undefined, true],
  ['setCloseToTray', 'setCloseToTray', [false], 'set_close_to_tray', [{ enabled: false }], false],
  [
    'getSpotifyWebPlayback',
    'getSpotifyWebPlayback',
    [],
    'get_spotify_web_playback',
    undefined,
    true,
  ],
  [
    'setSpotifyWebPlayback',
    'setSpotifyWebPlayback',
    [false],
    'set_spotify_web_playback',
    [{ enabled: false }],
    false,
  ],
  ['backUpLibrary', 'backUpLibrary', [], 'back_up_library', undefined, 'library-1.db'],
  ['openBackupsFolder', 'openBackupsFolder', [], 'open_backups_folder', undefined],
  ['takeBackupProblem', 'takeBackupProblem', [], 'take_backup_problem', undefined, null],
  ['getSoundcloudStatus', 'getSoundcloudStatus', [], 'get_soundcloud_status', undefined, { revision: 1 }],
  ['connectSoundcloud', 'connectSoundcloud', [], 'connect_soundcloud', undefined],
  ['disconnectSoundcloud', 'disconnectSoundcloud', [], 'disconnect_soundcloud', undefined],
  ['checkSoundcloud', 'checkSoundcloud', [], 'check_soundcloud', undefined],
  ['resumeSoundcloud', 'resumeSoundcloud', [], 'resume_soundcloud', undefined],
  ['getSoundcloudImport', 'getSoundcloudImport', [], 'get_soundcloud_import', undefined, { revision: 1 }],
  [
    'getSoundcloudSlice',
    'getSoundcloudSlice',
    [0, 10],
    'get_soundcloud_slice',
    [{ offset: 0, limit: 10 }],
    { tracks: [] },
  ],
  ['importFromSoundcloud', 'importFromSoundcloud', [], 'import_from_soundcloud', undefined],
  ['cancelSoundcloudImport', 'cancelSoundcloudImport', [], 'cancel_soundcloud_import', undefined],
  ['getYoutubeImport', 'getYoutubeImport', [], 'get_youtube_import', undefined, { revision: 1 }],
  ['getYoutubeSlice', 'getYoutubeSlice', [3, 4], 'get_youtube_slice', [{ offset: 3, limit: 4 }], { total: 0 }],
  ['importFromYoutube', 'importFromYoutube', [], 'import_from_youtube', undefined],
  ['cancelYoutubeImport', 'cancelYoutubeImport', [], 'cancel_youtube_import', undefined],
  ['getSpotifyPlayback', 'getSpotifyPlayback', [], 'get_spotify_playback', undefined, { revision: 1 }],
  ['connectSpotifyPlayback', 'connectSpotifyPlayback', [], 'connect_spotify_playback', undefined],
  ['disconnectSpotifyPlayback', 'disconnectSpotifyPlayback', [], 'disconnect_spotify_playback', undefined],
  ['getSpotifyImport', 'getSpotifyImport', [], 'get_spotify_import', undefined, { revision: 1 }],
  [
    'getSpotifySlice',
    'getSpotifySlice',
    [10, 5],
    'get_spotify_slice',
    [{ offset: 10, limit: 5 }],
    { tracks: [] },
  ],
  ['importFromSpotify', 'importFromSpotify', [], 'import_from_spotify', undefined],
  ['cancelSpotifyImport', 'cancelSpotifyImport', [], 'cancel_spotify_import', undefined],
  ['getMatching', 'getMatching', [], 'get_matching', undefined, { revision: 1 }],
  ['resumeMatching', 'resumeMatching', [], 'resume_matching', undefined],
  ['getReviewSlice', 'getReviewSlice', [0, 20], 'get_review_slice', [{ offset: 0, limit: 20 }], { tracks: [] }],
  ['playMatch', 'playMatch', ['track-1', 'video-1'], 'play_match', [{ trackId: 'track-1', video: 'video-1' }]],
  ['acceptMatch', 'acceptMatch', ['track-1', 'video-1'], 'accept_match', [{ trackId: 'track-1', video: 'video-1' }]],
  [
    'searchReplacements',
    'searchReplacements',
    ['miles davis'],
    'search_replacements',
    [{ query: 'miles davis' }],
    [],
  ],
  [
    'replaceMatch',
    'replaceMatch',
    ['track-1', 'video-2'],
    'replace_match',
    [{ trackId: 'track-1', video: 'video-2' }],
  ],
  ['keepSpotifyMatch', 'keepSpotifyMatch', ['track-1'], 'keep_spotify_match', [{ trackId: 'track-1' }]],
  ['playSpotifyMatch', 'playSpotifyMatch', ['track-1'], 'play_spotify_match', [{ trackId: 'track-1' }]],
];

describe('tauriBridge invoke wrappers', () => {
  it.each(invokeCases)(
    '%s calls %s with the expected command and arguments',
    async (_label, method, args, command, invokeArgs, result) => {
      mockedInvoke.mockResolvedValue(result as never);
      const fn = tauriBridge[method] as (...a: unknown[]) => Promise<unknown>;
      const value = await fn(...args);

      if (invokeArgs === undefined) {
        expect(mockedInvoke).toHaveBeenCalledWith(command);
      } else {
        expect(mockedInvoke).toHaveBeenCalledWith(command, ...invokeArgs);
      }
      if (result !== undefined) {
        expect(value).toEqual(result);
      }
    },
  );

  it('propagates invoke rejections', async () => {
    const error = new Error('backend failed');
    mockedInvoke.mockRejectedValue(error);

    await expect(tauriBridge.getHome(null)).rejects.toBe(error);
  });
});

type EventCase = [keyof Bridge, string, unknown];

const eventCases: EventCase[] = [
  ['onSearchChanged', 'search-changed', { query: 'miles' }],
  ['onNavigationChanged', 'navigation-changed', { route: { view: 'home' } }],
  ['onPlayerChanged', 'player-changed', { status: 'playing' }],
  ['onPlayerPosition', 'player-position', { revision: 1, positionMs: 500 }],
  ['onLikesChanged', 'likes-changed', { trackId: 't1', liked: true }],
  ['onHistoryChanged', 'history-changed', { playedCount: 3 }],
  ['onPlaylistsChanged', 'playlists-changed', { revision: 1, playlists: [] }],
  ['onAccountChanged', 'account-changed', 'connected'],
  ['onSignInFailed', 'sign-in-failed', 'denied'],
  ['onYoutubeStatusChanged', 'youtube-status-changed', { revision: 1 }],
  ['onSoundcloudChanged', 'soundcloud-changed', { revision: 1 }],
  ['onSoundcloudImportChanged', 'soundcloud-import-changed', { revision: 1 }],
  ['onYoutubeImportChanged', 'youtube-import-changed', { revision: 1 }],
  ['onSpotifyImportChanged', 'spotify-import-changed', { revision: 1 }],
  ['onSpotifyPlaybackChanged', 'spotify-playback-changed', { revision: 1 }],
  ['onSpotifyWebPlaybackChanged', 'spotify-web-playback-changed', false],
  ['onMatchingChanged', 'matching-changed', { revision: 1 }],
  ['onBackupFailed', 'library-backup-failed', 'the disk is full'],
];

describe('tauriBridge event wrappers', () => {
  it.each(eventCases)(
    '%s listens on %s and forwards the payload',
    async (method, eventName, payload) => {
      const unlisten = vi.fn();
      mockedListen.mockImplementation(async (_name, cb) => {
        cb({ payload } as never);
        return unlisten;
      });

      const handler = vi.fn();
      const fn = tauriBridge[method] as (h: (p: unknown) => void) => Promise<() => void>;
      const stop = await fn(handler);

      expect(mockedListen).toHaveBeenCalledWith(eventName, expect.any(Function));
      expect(handler).toHaveBeenCalledWith(payload);
      expect(stop).toBe(unlisten);
    },
  );

  it('onSpotifyAdSkipped listens and calls handler with no payload', async () => {
    const unlisten = vi.fn();
    mockedListen.mockImplementation(async (_name, cb) => {
      cb({ payload: undefined } as never);
      return unlisten;
    });

    const handler = vi.fn();
    const stop = await tauriBridge.onSpotifyAdSkipped(handler);

    expect(mockedListen).toHaveBeenCalledWith('spotify-ad-skipped', expect.any(Function));
    expect(handler).toHaveBeenCalledWith();
    expect(stop).toBe(unlisten);
  });
});
