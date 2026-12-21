import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** Versions known locally, with no sidecar process started to read them. */
export interface AboutInfo {
  lumenVersion: string;
  ytdlpVersion: string;
  ytdlpSource: 'bundled' | 'updated';
  ytdlpUpdateRejected: boolean;
  denoVersion?: string;
  licensesAvailable: boolean;
}

/** A release newer than the running app. Mirrors src-tauri/src/release. */
export interface AvailableUpdate {
  version: string;
}

export interface SystemBridge {
  /** The versions Lumen uses and whether bundled licence notices are available. */
  getAboutInfo(): Promise<AboutInfo>;
  /** A plain-text report for bug reports: versions, service states and the log's end. */
  getDiagnostics(): Promise<string>;
  /** Shows the bundled third-party licences folder in Explorer. */
  openLicensesFolder(): Promise<void>;
  /** Whether Rust keeps the bundled yt-dlp current from its GitHub releases. */
  getYtdlpAutoUpdate(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setYtdlpAutoUpdate(enabled: boolean): Promise<boolean>;
  /** Whether Rust brings the library up to date by itself now and then. */
  getAutoUpdateLibrary(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setAutoUpdateLibrary(enabled: boolean): Promise<boolean>;
  /** Whether closing the window keeps Lumen playing in the tray. */
  getCloseToTray(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setCloseToTray(enabled: boolean): Promise<boolean>;
  /** Whether the window is the mini player. It never is at launch. */
  getMiniPlayer(): Promise<boolean>;
  /** Turns the window into the mini player or back. Answers with the mode as it now is. */
  setMiniPlayer(on: boolean): Promise<boolean>;
  /** Moves the mini player with the mouse, from a press on its background. */
  dragMiniPlayer(): Promise<void>;
  /** The window became the mini player (`true`) or the normal window again. */
  onMiniPlayerChanged(handler: (on: boolean) => void): Promise<() => void>;

  /** The newer release found before anyone listened, else `null`. */
  getAvailableUpdate(): Promise<AvailableUpdate | null>;
  /** Rust found a newer release. */
  onUpdateAvailable(handler: (update: AvailableUpdate) => void): Promise<() => void>;
  /** Opens that release's page in the default browser. */
  openReleasePage(): Promise<void>;

  /** Copies the library now. Answers with the file name of the copy. */
  backUpLibrary(): Promise<string>;
  /** Shows the folder of library backups in Explorer. */
  openBackupsFolder(): Promise<void>;
  /** The reason a backup failed while nobody was listening, once; else `null`. */
  takeBackupProblem(): Promise<string | null>;
  /** A backup made in the background failed; the reason is in words. */
  onBackupFailed(handler: (reason: string) => void): Promise<() => void>;
  /** Shows the folder with Lumen's log files in the file explorer. */
  openLogsFolder(): Promise<void>;
}

/** Must match MINI_PLAYER_CHANGED in src-tauri/src/ipc/mini.rs. */
const MINI_PLAYER_CHANGED = 'mini-player-changed';
/** Must match the name in src-tauri/src/ipc/backups.rs. */
const BACKUP_FAILED = 'library-backup-failed';
/** Must match the name in src-tauri/src/ipc/release.rs. */
const UPDATE_AVAILABLE = 'update-available';

export const systemBridge: SystemBridge = {
  getAboutInfo: () => invoke<AboutInfo>('get_about_info'),
  getDiagnostics: () => invoke<string>('get_diagnostics'),
  openLicensesFolder: () => invoke('open_licenses_folder'),
  getYtdlpAutoUpdate: () => invoke<boolean>('get_ytdlp_auto_update'),
  setYtdlpAutoUpdate: (enabled) => invoke<boolean>('set_ytdlp_auto_update', { enabled }),
  getAutoUpdateLibrary: () => invoke<boolean>('get_auto_update_library'),
  setAutoUpdateLibrary: (enabled) => invoke<boolean>('set_auto_update_library', { enabled }),
  getCloseToTray: () => invoke<boolean>('get_close_to_tray'),
  setCloseToTray: (enabled) => invoke<boolean>('set_close_to_tray', { enabled }),
  getMiniPlayer: () => invoke<boolean>('get_mini_player'),
  setMiniPlayer: (on) => invoke<boolean>('set_mini_player', { on }),
  dragMiniPlayer: () => invoke('drag_mini_player'),
  onMiniPlayerChanged: (handler) =>
    listen<boolean>(MINI_PLAYER_CHANGED, (event) => handler(event.payload)),
  getAvailableUpdate: () => invoke<AvailableUpdate | null>('get_available_update'),
  onUpdateAvailable: (handler) =>
    listen<AvailableUpdate>(UPDATE_AVAILABLE, (event) => handler(event.payload)),
  openReleasePage: () => invoke('open_release_page'),
  backUpLibrary: () => invoke<string>('back_up_library'),
  openBackupsFolder: () => invoke('open_backups_folder'),
  takeBackupProblem: () => invoke<string | null>('take_backup_problem'),
  onBackupFailed: (handler) => listen<string>(BACKUP_FAILED, (event) => handler(event.payload)),
  openLogsFolder: () => invoke('open_logs_folder'),
};
