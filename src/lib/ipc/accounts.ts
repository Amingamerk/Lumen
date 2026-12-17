import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

// The account. Mirrors src-tauri/src/sources/youtube/account.rs. The webview
// never learns more about the session than this.

export type AccountStatus = 'connected' | 'expired' | 'disconnected';

// The gate and the session check. Mirrors
// src-tauri/src/sources/youtube/service.rs.

export type PauseReason =
  | 'botCheck'
  | 'repeatedFailures'
  | 'stateUnreadable'
  | 'stateUnwritable'
  | 'expiryUnsaved';

/** Whether YouTube requests may go out. */
export type GateView =
  | { state: 'ready' }
  | { state: 'coolingDown'; untilMs: number }
  | { state: 'paused'; reason: PauseReason };

/** Whether the stored session has been seen to work. */
export type SessionCheck = 'unchecked' | 'checking' | 'verified' | 'offline' | 'unexpected';

export interface ServiceStatus {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  gate: GateView;
  check: SessionCheck;
}

// The SoundCloud account. Mirrors
// src-tauri/src/sources/soundcloud/service/. The webview never learns more
// about the session than this.

export interface SoundcloudStatus {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  account: AccountStatus;
  /** Who is signed in, once SoundCloud has said. */
  name: string | null;
  /** Whether the sign-in is being checked. */
  checking: boolean;
  /** Why the latest check or sign-in failed. */
  problem: string | null;
  gate: GateView;
}

// The Spotify playback account. Mirrors
// src-tauri/src/sources/spotify/playback.rs. The webview never learns more
// about the session than this.

export interface SpotifyPlayback {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  connected: boolean;
  /** Why the latest login came to nothing, if there is something to say. */
  problem: string | null;
  /** Why no song can start for now. Mirrors web_player/gate.rs. */
  paused: SpotifyPause | null;
}

export type SpotifyPause =
  /** A cool-down, in Unix milliseconds. */
  | { kind: 'until'; untilMs: number }
  /** Until the playback account signs in again. */
  | { kind: 'login' }
  /** The pacing history cannot be read or written. */
  | { kind: 'history' };

export interface DisconnectFailure {
  service: string;
  message: string;
}

export interface AccountsBridge {
  getAccountStatus(): Promise<AccountStatus>;
  /** Opens the sign-in window, or focuses it. The outcome arrives as an event. */
  signIn(): Promise<void>;
  disconnect(): Promise<void>;
  disconnectAllServices(): Promise<DisconnectFailure[]>;
  onAccountChanged(handler: (status: AccountStatus) => void): Promise<() => void>;
  /** Why a sign-in window could not be read or its session saved. */
  onSignInFailed(handler: (reason: string) => void): Promise<() => void>;

  getYoutubeStatus(): Promise<ServiceStatus>;
  /** Ends a pause. Sends nothing to YouTube. The outcome arrives as an event. */
  resumeYoutube(): Promise<void>;
  onYoutubeStatusChanged(handler: (status: ServiceStatus) => void): Promise<() => void>;

  getSoundcloudStatus(): Promise<SoundcloudStatus>;
  /** Opens the SoundCloud login window, or focuses it. The outcome arrives as events. */
  connectSoundcloud(): Promise<void>;
  /** Forgets the SoundCloud sign-in. */
  disconnectSoundcloud(): Promise<void>;
  /** Asks SoundCloud once more who is signed in. */
  checkSoundcloud(): Promise<void>;
  /** Ends a pause. Sends nothing to SoundCloud. */
  resumeSoundcloud(): Promise<void>;
  onSoundcloudChanged(handler: (status: SoundcloudStatus) => void): Promise<() => void>;

  getSpotifyPlayback(): Promise<SpotifyPlayback>;
  /** Whether Spotify songs may play through Spotify's web player. */
  getSpotifyWebPlayback(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setSpotifyWebPlayback(enabled: boolean): Promise<boolean>;
  onSpotifyWebPlaybackChanged(handler: (enabled: boolean) => void): Promise<() => void>;
  /**
   * Opens the login window of the separate playback account, or focuses it. The
   * outcome arrives as events.
   */
  connectSpotifyPlayback(): Promise<void>;
  /** Forgets the playback account. */
  disconnectSpotifyPlayback(): Promise<void>;
  onSpotifyPlaybackChanged(handler: (status: SpotifyPlayback) => void): Promise<() => void>;
}

/** Must match the names in src-tauri/src/ipc/account.rs. */
const ACCOUNT_CHANGED = 'account-changed';
const SIGN_IN_FAILED = 'sign-in-failed';
/** Must match the name in src-tauri/src/ipc/youtube.rs. */
const YOUTUBE_STATUS_CHANGED = 'youtube-status-changed';
/** Must match the name in src-tauri/src/ipc/soundcloud.rs. */
const SOUNDCLOUD_CHANGED = 'soundcloud-changed';
/** Must match the name in src-tauri/src/ipc/spotify_playback.rs. */
const SPOTIFY_PLAYBACK_CHANGED = 'spotify-playback-changed';
/** Must match the name in src-tauri/src/ipc/spotify_player.rs. */
const SPOTIFY_WEB_PLAYBACK_CHANGED = 'spotify-web-playback-changed';

export const accountsBridge: AccountsBridge = {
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
  onYoutubeStatusChanged: (handler) =>
    listen<ServiceStatus>(YOUTUBE_STATUS_CHANGED, (event) => handler(event.payload)),
  getSoundcloudStatus: () => invoke<SoundcloudStatus>('get_soundcloud_status'),
  connectSoundcloud: () => invoke('connect_soundcloud'),
  disconnectSoundcloud: () => invoke('disconnect_soundcloud'),
  checkSoundcloud: () => invoke('check_soundcloud'),
  resumeSoundcloud: () => invoke('resume_soundcloud'),
  onSoundcloudChanged: (handler) =>
    listen<SoundcloudStatus>(SOUNDCLOUD_CHANGED, (event) => handler(event.payload)),
  getSpotifyPlayback: () => invoke<SpotifyPlayback>('get_spotify_playback'),
  getSpotifyWebPlayback: () => invoke<boolean>('get_spotify_web_playback'),
  setSpotifyWebPlayback: (enabled) => invoke<boolean>('set_spotify_web_playback', { enabled }),
  onSpotifyWebPlaybackChanged: (handler) =>
    listen<boolean>(SPOTIFY_WEB_PLAYBACK_CHANGED, (event) => handler(event.payload)),
  connectSpotifyPlayback: () => invoke('connect_spotify_playback'),
  disconnectSpotifyPlayback: () => invoke('disconnect_spotify_playback'),
  onSpotifyPlaybackChanged: (handler) =>
    listen<SpotifyPlayback>(SPOTIFY_PLAYBACK_CHANGED, (event) => handler(event.payload)),
};
