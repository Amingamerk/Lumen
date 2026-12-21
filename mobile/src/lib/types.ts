export type ServiceId = 'youtube' | 'soundcloud' | 'spotify';

export const SERVICES: readonly ServiceId[] = ['youtube', 'soundcloud', 'spotify'];

export const SERVICE_NAMES: Record<ServiceId, string> = {
  youtube: 'YouTube Music',
  soundcloud: 'SoundCloud',
  spotify: 'Spotify',
};

export type GateStatus = 'active' | 'cooling_down' | 'paused' | 'expired';

export interface AccountHealth {
  service: ServiceId;
  status: GateStatus;
  /** A short human line, for example when the cooldown ends. Never a secret. */
  detail: string;
}

export interface Track {
  id: string;
  title: string;
  artist: string;
  source: ServiceId;
}

export interface HomeRow {
  id: string;
  title: string;
  tracks: Track[];
}

export interface RadioResult {
  playlist: string;
  added: number;
}

export type ReviewReason = 'low_confidence' | 'unmatched';

export interface ReviewItem {
  id: string;
  title: string;
  artist: string;
  reason: ReviewReason;
  /** The current best guess, when there is one. */
  current: { title: string; artist: string; source: ServiceId; score: number } | null;
}

export interface Candidate {
  id: string;
  title: string;
  artist: string;
  source: ServiceId;
  /** Duration difference to the Spotify track, in seconds. */
  offBySec: number;
}

export type UpdateState = 'idle' | 'running';

export interface LibraryStatus {
  updates: Record<ServiceId, { state: UpdateState; lastRun: string | null }>;
  queue: { done: number; total: number };
  lastBackup: string | null;
}

export interface BackupResult {
  at: string;
}

/** Everything the screens need from lumen-server. */
export interface Api {
  accounts(): Promise<AccountHealth[]>;
  saveSession(service: ServiceId, secret: string): Promise<void>;
  refreshSession(service: ServiceId): Promise<void>;
  home(): Promise<HomeRow[]>;
  startRadio(trackId: string, playlist: string): Promise<RadioResult>;
  reviewList(): Promise<ReviewItem[]>;
  searchMatches(query: string, service: Exclude<ServiceId, 'spotify'>): Promise<Candidate[]>;
  saveMatch(itemId: string, candidate: Candidate): Promise<void>;
  libraryStatus(): Promise<LibraryStatus>;
  runUpdate(service: ServiceId): Promise<void>;
  backup(): Promise<BackupResult>;
}

export const DEFAULT_RADIO_PLAYLIST = 'Lumen Radio';
