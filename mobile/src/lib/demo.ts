import type { Api, Candidate, HomeRow, LibraryStatus, ReviewItem, ServiceId, Track } from './types';

const t = (id: string, title: string, artist: string, source: ServiceId = 'youtube'): Track => ({
  id,
  title,
  artist,
  source,
});

const HOME: HomeRow[] = [
  {
    id: 'because',
    title: 'Because you played Midnight City',
    tracks: [
      t('d1', 'Wait', 'M83'),
      t('d2', 'Intro', 'The xx', 'soundcloud'),
      t('d3', 'Genesis', 'Grimes'),
    ],
  },
  {
    id: 'artists',
    title: 'More from artists you like',
    tracks: [
      t('d4', 'Reckoner', 'Radiohead'),
      t('d5', 'Weird Fishes', 'Radiohead'),
      t('d6', 'Gold Lion', 'Yeah Yeah Yeahs', 'spotify'),
    ],
  },
  {
    id: 'rediscover',
    title: 'Rediscover',
    tracks: [t('d7', 'Teardrop', 'Massive Attack'), t('d8', 'Glory Box', 'Portishead')],
  },
];

const REVIEW: ReviewItem[] = [
  {
    id: 'r1',
    title: 'Holocene',
    artist: 'Bon Iver',
    reason: 'low_confidence',
    current: { title: 'Holocene (Live)', artist: 'Bon Iver', source: 'youtube', score: 71 },
  },
  { id: 'r2', title: 'Nightcall', artist: 'Kavinsky', reason: 'unmatched', current: null },
];

/** An in-memory server for design work and tests. Nothing leaves the page. */
export function createDemoApi(delayMs = 150): Api {
  const wait = () => new Promise<void>((resolve) => setTimeout(resolve, delayMs));
  const health = {
    youtube: { status: 'active', detail: 'Last check 2 min ago' },
    soundcloud: { status: 'cooling_down', detail: 'Back in 12 min' },
    spotify: { status: 'expired', detail: 'Sign in again' },
  } as const;
  const accounts = (Object.keys(health) as ServiceId[]).map((service) => ({
    service,
    ...health[service],
  })) as Awaited<ReturnType<Api['accounts']>>;
  let review = [...REVIEW];
  const status: LibraryStatus = {
    updates: {
      youtube: { state: 'idle', lastRun: '2026-12-20 21:04' },
      soundcloud: { state: 'idle', lastRun: null },
      spotify: { state: 'idle', lastRun: '2026-12-19 08:30' },
    },
    queue: { done: 412, total: 1280 },
    lastBackup: '2026-12-21 03:00',
  };

  return {
    async accounts() {
      await wait();
      return accounts.map((a) => ({ ...a }));
    },
    async saveSession(service) {
      await wait();
      const entry = accounts.find((a) => a.service === service);
      if (entry) {
        entry.status = 'active';
        entry.detail = 'Session saved just now';
      }
    },
    async refreshSession(service) {
      await wait();
      const entry = accounts.find((a) => a.service === service);
      if (entry) entry.detail = 'Refreshed just now';
    },
    async home() {
      await wait();
      return HOME.map((row) => ({ ...row, tracks: [...row.tracks] }));
    },
    async startRadio(_trackId, playlist) {
      await wait();
      return { playlist, added: 25 };
    },
    async reviewList() {
      await wait();
      return review.map((item) => ({ ...item }));
    },
    async searchMatches(query, service) {
      await wait();
      const base = query.trim() || 'Result';
      const out: Candidate[] = [
        { id: `${service}-1`, title: base, artist: 'Original artist', source: service, offBySec: 0 },
        { id: `${service}-2`, title: `${base} (Remix)`, artist: 'Someone else', source: service, offBySec: 7 },
      ];
      return out;
    },
    async saveMatch(itemId) {
      await wait();
      review = review.filter((item) => item.id !== itemId);
    },
    async libraryStatus() {
      await wait();
      return structuredClone(status);
    },
    async runUpdate(service) {
      await wait();
      status.updates[service] = { state: 'running', lastRun: status.updates[service].lastRun };
    },
    async backup() {
      await wait();
      status.lastBackup = '2026-12-21 12:00';
      return { at: status.lastBackup };
    },
  };
}
