import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  Bridge,
  PlayerPosition,
  PlayerState,
  QueueSlice,
} from './core';

/** Must match the names in src-tauri/src/ipc/player/. */
const PLAYER_CHANGED = 'player-changed';
const PLAYER_POSITION = 'player-position';
/** Must match the name in src-tauri/src/ipc/spotify_player.rs. */
const SPOTIFY_AD_SKIPPED = 'spotify-ad-skipped';

export const playerBridge: Pick<Bridge, 'getPlayerState' | 'getQueue' | 'getQueueHistory' | 'playSearchResult' | 'playHitPage' | 'togglePlay' | 'switchSource' | 'nextTrack' | 'previousTrack' | 'seek' | 'seekBy' | 'setVolume' | 'changeVolume' | 'moveQueueEntry' | 'queueTrack' | 'startRadio' | 'jumpToQueueEntry' | 'removeQueueEntry' | 'clearQueue' | 'toggleShuffle' | 'cycleRepeat' | 'toggleQueue' | 'onPlayerChanged' | 'onPlayerPosition' | 'onSpotifyAdSkipped'> = {
  getPlayerState: () => invoke<PlayerState>('get_player_state'),
  getQueue: (offset, limit) => invoke<QueueSlice>('get_queue', { offset, limit }),
  getQueueHistory: (offset, limit) =>
    invoke<QueueSlice>('get_queue_history', { offset, limit }),
  playSearchResult: (trackId, source) => invoke('play_search_result', { trackId, source }),
  playHitPage: (id, position, trackId, source, album) =>
    invoke('play_hit_page', { id, position, trackId, source, album }),
  togglePlay: () => invoke('toggle_play'),
  switchSource: (source) => invoke('switch_source', { source }),
  nextTrack: () => invoke('next_track'),
  previousTrack: () => invoke('previous_track'),
  seek: (positionMs) => invoke('seek', { positionMs }),
  seekBy: (deltaMs) => invoke('seek_by', { deltaMs }),
  setVolume: (volume) => invoke('set_volume', { volume }),
  changeVolume: (delta) => invoke('change_volume', { delta }),
  moveQueueEntry: (key, before) => invoke('move_queue_entry', { key, before }),
  queueTrack: (trackId, placement) => invoke('queue_track', { trackId, placement }),
  startRadio: (trackId) => invoke<string | null>('start_radio', { trackId }),
  jumpToQueueEntry: (key) => invoke('jump_to_queue_entry', { key }),
  removeQueueEntry: (key) => invoke('remove_queue_entry', { key }),
  clearQueue: () => invoke('clear_queue'),
  toggleShuffle: () => invoke('toggle_shuffle'),
  cycleRepeat: () => invoke('cycle_repeat'),
  toggleQueue: () => invoke('toggle_queue'),
  onPlayerChanged: (handler) =>
    listen<PlayerState>(PLAYER_CHANGED, (event) => handler(event.payload)),
  onPlayerPosition: (handler) =>
    listen<PlayerPosition>(PLAYER_POSITION, (event) => handler(event.payload)),
  onSpotifyAdSkipped: (handler) => listen(SPOTIFY_AD_SKIPPED, () => handler()),
};
