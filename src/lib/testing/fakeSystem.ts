import type { AboutInfo, AvailableUpdate } from '../ipc';
import type { FakeContext } from './fakeContext';

export function createFakeSystem(ctx: FakeContext) {
  const backupFailedHandlers = new Set<(reason: string) => void>();
  const updateHandlers = new Set<(update: AvailableUpdate) => void>();
  const miniPlayerHandlers = new Set<(on: boolean) => void>();
  const maximizedHandlers = new Set<(maximized: boolean) => void>();
  const fullscreenHandlers = new Set<(fullscreen: boolean) => void>();

  const part = {
    /** The file name `backUpLibrary` answers with. */
    backupFile: 'library-20261204T101500Z.db',
    /** What `takeBackupProblem` answers, once. */
    backupProblem: null as string | null,
    /** What `getAvailableUpdate` answers. */
    availableUpdate: null as AvailableUpdate | null,
    /** What `getYtdlpAutoUpdate` answers. */
    ytdlpAutoUpdate: true,
    /** What `getAutoUpdateLibrary` answers. */
    autoUpdateLibrary: true,
    aboutInfo: {
      lumenVersion: '1.0.0',
      ytdlpVersion: '2026.11.23',
      ytdlpSource: 'bundled',
      ytdlpUpdateRejected: false,
      denoVersion: 'v2.9.8',
      licensesAvailable: true,
    } as AboutInfo,
    /** What `getDiagnostics` answers. */
    diagnostics: 'Lumen diagnostics',
    /** What `getCloseToTray` answers. */
    closeToTray: true,
    /** What `getMiniPlayer` answers; `setMiniPlayer` changes it and tells the listeners. */
    miniPlayer: false,
    get miniPlayerListeners() {
      return miniPlayerHandlers.size;
    },
    get systemListeners() {
      return (
        backupFailedHandlers.size +
        updateHandlers.size +
        maximizedHandlers.size +
        fullscreenHandlers.size
      );
    },
    /** What `isWindowMaximized` answers. */
    windowMaximized: false,
    emitWindowMaximized(maximized: boolean) {
      part.windowMaximized = maximized;
      for (const handler of maximizedHandlers) handler(maximized);
    },
    /** What `isWindowFullscreen` answers. */
    windowFullscreen: false,
    emitWindowFullscreen(fullscreen: boolean) {
      part.windowFullscreen = fullscreen;
      for (const handler of fullscreenHandlers) handler(fullscreen);
    },
    async setWindowFullscreen(fullscreen: boolean): Promise<void> {
      await ctx.command('setWindowFullscreen', fullscreen);
      if (fullscreen !== part.windowFullscreen) part.emitWindowFullscreen(fullscreen);
    },
    async isWindowFullscreen(): Promise<boolean> {
      ctx.calls.push('isWindowFullscreen');
      return part.windowFullscreen;
    },
    async onWindowFullscreenChanged(handler: (fullscreen: boolean) => void) {
      ctx.calls.push('onWindowFullscreenChanged');
      fullscreenHandlers.add(handler);
      return () => {
        fullscreenHandlers.delete(handler);
      };
    },
    minimizeWindow: () => ctx.command('minimizeWindow'),
    async toggleMaximizeWindow(): Promise<void> {
      await ctx.command('toggleMaximizeWindow');
      part.emitWindowMaximized(!part.windowMaximized);
    },
    closeWindow: () => ctx.command('closeWindow'),
    startWindowDrag: () => ctx.command('startWindowDrag'),
    async isWindowMaximized(): Promise<boolean> {
      ctx.calls.push('isWindowMaximized');
      return part.windowMaximized;
    },
    async onWindowMaximizedChanged(handler: (maximized: boolean) => void) {
      ctx.calls.push('onWindowMaximizedChanged');
      maximizedHandlers.add(handler);
      return () => {
        maximizedHandlers.delete(handler);
      };
    },
    async backUpLibrary(): Promise<string> {
      await ctx.command('backUpLibrary');
      return part.backupFile;
    },
    openBackupsFolder: () => ctx.command('openBackupsFolder'),
    async takeBackupProblem(): Promise<string | null> {
      ctx.calls.push('takeBackupProblem');
      const problem = part.backupProblem;
      part.backupProblem = null;
      return problem;
    },
    async onBackupFailed(handler: (reason: string) => void) {
      ctx.calls.push('onBackupFailed');
      backupFailedHandlers.add(handler);
      return () => {
        backupFailedHandlers.delete(handler);
      };
    },
    emitBackupFailed(reason: string) {
      for (const handler of backupFailedHandlers) handler(reason);
    },
    async getAvailableUpdate(): Promise<AvailableUpdate | null> {
      ctx.calls.push('getAvailableUpdate');
      return part.availableUpdate;
    },
    async onUpdateAvailable(handler: (update: AvailableUpdate) => void) {
      ctx.calls.push('onUpdateAvailable');
      updateHandlers.add(handler);
      return () => {
        updateHandlers.delete(handler);
      };
    },
    emitUpdateAvailable(update: AvailableUpdate) {
      for (const handler of updateHandlers) handler(update);
    },
    openReleasePage: () => ctx.command('openReleasePage'),
    async getAboutInfo(): Promise<AboutInfo> {
      ctx.calls.push('getAboutInfo');
      return part.aboutInfo;
    },
    async getDiagnostics(): Promise<string> {
      await ctx.command('getDiagnostics');
      return part.diagnostics;
    },
    openLicensesFolder: () => ctx.command('openLicensesFolder'),
    async getYtdlpAutoUpdate(): Promise<boolean> {
      ctx.calls.push('getYtdlpAutoUpdate');
      return part.ytdlpAutoUpdate;
    },
    async setYtdlpAutoUpdate(enabled: boolean): Promise<boolean> {
      await ctx.command('setYtdlpAutoUpdate', enabled);
      part.ytdlpAutoUpdate = enabled;
      return enabled;
    },
    async getAutoUpdateLibrary(): Promise<boolean> {
      ctx.calls.push('getAutoUpdateLibrary');
      return part.autoUpdateLibrary;
    },
    async setAutoUpdateLibrary(enabled: boolean): Promise<boolean> {
      await ctx.command('setAutoUpdateLibrary', enabled);
      part.autoUpdateLibrary = enabled;
      return enabled;
    },
    openLogsFolder: () => ctx.command('openLogsFolder'),
    async getCloseToTray(): Promise<boolean> {
      ctx.calls.push('getCloseToTray');
      return part.closeToTray;
    },
    async setCloseToTray(enabled: boolean): Promise<boolean> {
      await ctx.command('setCloseToTray', enabled);
      part.closeToTray = enabled;
      return enabled;
    },
    emitMiniPlayer(on: boolean) {
      part.miniPlayer = on;
      for (const handler of miniPlayerHandlers) handler(on);
    },
    async getMiniPlayer(): Promise<boolean> {
      ctx.calls.push('getMiniPlayer');
      return part.miniPlayer;
    },
    async setMiniPlayer(on: boolean): Promise<boolean> {
      await ctx.command('setMiniPlayer', on);
      if (part.miniPlayer !== on) part.emitMiniPlayer(on);
      return on;
    },
    dragMiniPlayer: () => ctx.command('dragMiniPlayer'),
    async onMiniPlayerChanged(handler: (on: boolean) => void) {
      ctx.calls.push('onMiniPlayerChanged');
      miniPlayerHandlers.add(handler);
      return () => {
        miniPlayerHandlers.delete(handler);
      };
    },
  };

  return part;
}
