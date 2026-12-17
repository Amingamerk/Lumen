import type {
  AccountStatus,
  Candidate,
  DisconnectFailure,
  Matching,
  ReviewRow,
  ReviewSlice,
  ServiceStatus,
  SoundcloudImport,
  SoundcloudStatus,
  SpotifyImport,
  SpotifyPlayback,
  TrackRow,
  TrackSlice,
  YoutubeImport,
} from '../ipc';
import type { FakeContext } from './fakeContext';
import {
  matching,
  serviceStatus,
  soundcloudImport,
  soundcloudStatus,
  spotifyImport,
  spotifyPlayback,
  youtubeImport,
} from './fixtures';

export function createFakeServices(ctx: FakeContext) {
  const accountHandlers = new Set<(status: AccountStatus) => void>();
  const signInFailureHandlers = new Set<(reason: string) => void>();
  const youtubeHandlers = new Set<(status: ServiceStatus) => void>();
  const soundcloudHandlers = new Set<(status: SoundcloudStatus) => void>();
  const spotifyPlaybackHandlers = new Set<(status: SpotifyPlayback) => void>();
  const webPlaybackHandlers = new Set<(enabled: boolean) => void>();
  const spotifyHandlers = new Set<(status: SpotifyImport) => void>();
  const soundcloudImportHandlers = new Set<(status: SoundcloudImport) => void>();
  const youtubeImportHandlers = new Set<(status: YoutubeImport) => void>();
  const matchingHandlers = new Set<(status: Matching) => void>();

  const part = {
    /** What `getAccountStatus` answers. */
    accountStatus: 'disconnected' as AccountStatus,
    beforeAccountStatus: null as (() => Promise<unknown>) | null,
    disconnectAllResult: [] as DisconnectFailure[],
    get accountListeners() {
      return accountHandlers.size + signInFailureHandlers.size;
    },
    emitAccount(status: AccountStatus) {
      for (const handler of accountHandlers) handler(status);
    },
    emitSignInFailed(reason: string) {
      for (const handler of signInFailureHandlers) handler(reason);
    },
    async getAccountStatus(): Promise<AccountStatus> {
      ctx.calls.push('getAccountStatus');
      // Read before waiting, as an answer already on its way would be.
      const status = part.accountStatus;
      await part.beforeAccountStatus?.();
      return status;
    },
    signIn: () => ctx.command('signIn'),
    disconnect: () => ctx.command('disconnect'),
    async disconnectAllServices(): Promise<DisconnectFailure[]> {
      await ctx.command('disconnectAllServices');
      return part.disconnectAllResult;
    },
    async onAccountChanged(handler: (status: AccountStatus) => void) {
      ctx.calls.push('onAccountChanged');
      accountHandlers.add(handler);
      return () => {
        accountHandlers.delete(handler);
      };
    },
    async onSignInFailed(handler: (reason: string) => void) {
      ctx.calls.push('onSignInFailed');
      signInFailureHandlers.add(handler);
      return () => {
        signInFailureHandlers.delete(handler);
      };
    },

    /** What `getYoutubeStatus` answers. */
    youtubeStatus: serviceStatus({ revision: 0 }),
    beforeYoutubeStatus: null as (() => Promise<unknown>) | null,
    get youtubeListeners() {
      return youtubeHandlers.size;
    },
    emitYoutube(status: ServiceStatus) {
      for (const handler of youtubeHandlers) handler(status);
    },
    async getYoutubeStatus(): Promise<ServiceStatus> {
      ctx.calls.push('getYoutubeStatus');
      const status = part.youtubeStatus;
      await part.beforeYoutubeStatus?.();
      return status;
    },
    resumeYoutube: () => ctx.command('resumeYoutube'),
    async onYoutubeStatusChanged(handler: (status: ServiceStatus) => void) {
      ctx.calls.push('onYoutubeStatusChanged');
      youtubeHandlers.add(handler);
      return () => {
        youtubeHandlers.delete(handler);
      };
    },

    /** What `getSpotifyPlayback` answers. */
    spotifyPlayback: spotifyPlayback(),
    /** What `getSpotifyWebPlayback` answers. */
    spotifyWebPlayback: true,
    get spotifyPlaybackListeners() {
      return spotifyPlaybackHandlers.size;
    },
    get spotifyWebPlaybackListeners() {
      return webPlaybackHandlers.size;
    },
    emitSpotifyPlayback(status: SpotifyPlayback) {
      for (const handler of spotifyPlaybackHandlers) handler(status);
    },
    async getSpotifyPlayback(): Promise<SpotifyPlayback> {
      ctx.calls.push('getSpotifyPlayback');
      return part.spotifyPlayback;
    },
    async getSpotifyWebPlayback(): Promise<boolean> {
      ctx.calls.push('getSpotifyWebPlayback');
      return part.spotifyWebPlayback;
    },
    async setSpotifyWebPlayback(enabled: boolean): Promise<boolean> {
      await ctx.command('setSpotifyWebPlayback', enabled);
      part.spotifyWebPlayback = enabled;
      for (const handler of webPlaybackHandlers) handler(enabled);
      return enabled;
    },
    async onSpotifyWebPlaybackChanged(handler: (enabled: boolean) => void) {
      ctx.calls.push('onSpotifyWebPlaybackChanged');
      webPlaybackHandlers.add(handler);
      return () => {
        webPlaybackHandlers.delete(handler);
      };
    },
    connectSpotifyPlayback: () => ctx.command('connectSpotifyPlayback'),
    disconnectSpotifyPlayback: () => ctx.command('disconnectSpotifyPlayback'),
    async onSpotifyPlaybackChanged(handler: (status: SpotifyPlayback) => void) {
      ctx.calls.push('onSpotifyPlaybackChanged');
      spotifyPlaybackHandlers.add(handler);
      return () => {
        spotifyPlaybackHandlers.delete(handler);
      };
    },

    /** What `getSoundcloudStatus` answers. */
    soundcloud: soundcloudStatus({ revision: 0 }),
    get soundcloudListeners() {
      return soundcloudHandlers.size;
    },
    emitSoundcloud(status: SoundcloudStatus) {
      for (const handler of soundcloudHandlers) handler(status);
    },
    async getSoundcloudStatus(): Promise<SoundcloudStatus> {
      ctx.calls.push('getSoundcloudStatus');
      return part.soundcloud;
    },
    connectSoundcloud: () => ctx.command('connectSoundcloud'),
    disconnectSoundcloud: () => ctx.command('disconnectSoundcloud'),
    checkSoundcloud: () => ctx.command('checkSoundcloud'),
    resumeSoundcloud: () => ctx.command('resumeSoundcloud'),
    async onSoundcloudChanged(handler: (status: SoundcloudStatus) => void) {
      ctx.calls.push('onSoundcloudChanged');
      soundcloudHandlers.add(handler);
      return () => {
        soundcloudHandlers.delete(handler);
      };
    },

    /** What `getMatching` answers. */
    matching: matching(),
    /** The rows `getReviewSlice` answers from. */
    review: [] as ReviewRow[],
    /** What `searchReplacements` answers. */
    replacements: [] as Candidate[],
    get importListeners() {
      return (
        matchingHandlers.size +
        soundcloudImportHandlers.size +
        youtubeImportHandlers.size +
        spotifyHandlers.size
      );
    },
    emitMatching(status: Matching) {
      for (const handler of matchingHandlers) handler(status);
    },
    async getMatching(): Promise<Matching> {
      ctx.calls.push('getMatching');
      return part.matching;
    },
    resumeMatching: () => ctx.command('resumeMatching'),
    async onMatchingChanged(handler: (status: Matching) => void) {
      ctx.calls.push('onMatchingChanged');
      matchingHandlers.add(handler);
      return () => {
        matchingHandlers.delete(handler);
      };
    },
    async getReviewSlice(offset: number, limit: number): Promise<ReviewSlice> {
      ctx.calls.push('getReviewSlice');
      const rows = part.review;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    playMatch: (trackId: string, video: string) => ctx.command('playMatch', trackId, video),
    acceptMatch: (trackId: string, video: string) => ctx.command('acceptMatch', trackId, video),
    async searchReplacements(query: string): Promise<Candidate[]> {
      await ctx.command('searchReplacements', query);
      return part.replacements;
    },
    replaceMatch: (trackId: string, video: string) => ctx.command('replaceMatch', trackId, video),
    keepSpotifyMatch: (trackId: string) => ctx.command('keepSpotifyMatch', trackId),
    playSpotifyMatch: (trackId: string) => ctx.command('playSpotifyMatch', trackId),

    /** What `getSoundcloudImport` answers. */
    soundcloudImported: soundcloudImport(),
    /** The rows `getSoundcloudSlice` answers from. */
    soundcloudSongs: [] as TrackRow[],
    failSoundcloudImport: null as string | null,
    emitSoundcloudImport(status: SoundcloudImport) {
      for (const handler of soundcloudImportHandlers) handler(status);
    },
    async getSoundcloudImport(): Promise<SoundcloudImport> {
      ctx.calls.push('getSoundcloudImport');
      if (part.failSoundcloudImport) throw part.failSoundcloudImport;
      return part.soundcloudImported;
    },
    async getSoundcloudSlice(offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getSoundcloudSlice');
      const rows = part.soundcloudSongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromSoundcloud: () => ctx.command('importFromSoundcloud'),
    updateFromSoundcloud: () => ctx.command('updateFromSoundcloud'),
    cancelSoundcloudImport: () => ctx.command('cancelSoundcloudImport'),
    async onSoundcloudImportChanged(handler: (status: SoundcloudImport) => void) {
      ctx.calls.push('onSoundcloudImportChanged');
      soundcloudImportHandlers.add(handler);
      return () => {
        soundcloudImportHandlers.delete(handler);
      };
    },

    /** What `getYoutubeImport` answers. */
    youtubeImported: youtubeImport(),
    /** The rows `getYoutubeSlice` answers from. */
    youtubeSongs: [] as TrackRow[],
    failYoutubeImport: null as string | null,
    emitYoutubeImport(status: YoutubeImport) {
      for (const handler of youtubeImportHandlers) handler(status);
    },
    async getYoutubeImport(): Promise<YoutubeImport> {
      ctx.calls.push('getYoutubeImport');
      if (part.failYoutubeImport) throw part.failYoutubeImport;
      return part.youtubeImported;
    },
    async getYoutubeSlice(offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getYoutubeSlice');
      const rows = part.youtubeSongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromYoutube: () => ctx.command('importFromYoutube'),
    updateFromYoutube: () => ctx.command('updateFromYoutube'),
    cancelYoutubeImport: () => ctx.command('cancelYoutubeImport'),
    async onYoutubeImportChanged(handler: (status: YoutubeImport) => void) {
      ctx.calls.push('onYoutubeImportChanged');
      youtubeImportHandlers.add(handler);
      return () => {
        youtubeImportHandlers.delete(handler);
      };
    },

    /** What `getSpotifyImport` answers. */
    spotify: spotifyImport(),
    /** The rows `getSpotifySlice` answers from. */
    spotifySongs: [] as TrackRow[],
    failSpotify: null as string | null,
    emitSpotify(status: SpotifyImport) {
      for (const handler of spotifyHandlers) handler(status);
    },
    async getSpotifyImport(): Promise<SpotifyImport> {
      ctx.calls.push('getSpotifyImport');
      if (part.failSpotify) throw part.failSpotify;
      return part.spotify;
    },
    async getSpotifySlice(offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getSpotifySlice');
      const rows = part.spotifySongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromSpotify: () => ctx.command('importFromSpotify'),
    updateFromSpotify: () => ctx.command('updateFromSpotify'),
    cancelSpotifyImport: () => ctx.command('cancelSpotifyImport'),
    async onSpotifyImportChanged(handler: (status: SpotifyImport) => void) {
      ctx.calls.push('onSpotifyImportChanged');
      spotifyHandlers.add(handler);
      return () => {
        spotifyHandlers.delete(handler);
      };
    },
  };

  return part;
}
