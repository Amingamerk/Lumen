// What an update of an import says: how far it is, and what it changed.

import { countLabel, formatClock, formatNumber } from './format';
import type { SoundcloudImport, SpotifyImport, UpdateChanges, YoutubeImport } from './ipc';
import type { SourceKind } from './ipc';

export type AnyImport = SoundcloudImport | SpotifyImport | YoutubeImport;

/** Whether an update is under way, a wait for the service included. */
export const isUpdating = (status: AnyImport): boolean =>
  status.update && (status.state === 'importing' || status.state === 'coolingDown');

/** What a running update is doing. */
export function updateStep(status: AnyImport): string {
  if (status.playlists && status.playlists.total > 0) {
    const { done, total } = status.playlists;
    return `Updating playlists: ${formatNumber(done)} of ${formatNumber(total)}`;
  }
  return 'Checking for new songs…';
}

/** What an update says while the service has asked for a wait. */
export const updateWait = (untilMs: number): string =>
  `Asked to slow down, goes on after ${formatClock(untilMs)}`;

/** What an update changed, in the words of its notice. */
export function changesMessage({ songs, playlists }: UpdateChanges): string {
  const parts = [
    songs > 0 ? countLabel(songs, 'new liked song', 'new liked songs') : null,
    playlists > 0 ? `${countLabel(playlists, 'playlist', 'playlists')} updated` : null,
  ].filter((part) => part !== null);
  return parts.length > 0 ? parts.join(', ') : 'Already up to date';
}

/**
 * Gives one notice of what changed once every update running is over, so the
 * updates of "Update all" are told together.
 */
export class UpdateReport {
  readonly #running = new Set<SourceKind>();
  #changes: UpdateChanges | null = null;
  readonly #say: (message: string) => void;

  constructor(say: (message: string) => void) {
    this.#say = say;
  }

  see(source: SourceKind, status: AnyImport) {
    if (isUpdating(status)) {
      this.#running.add(source);
      return;
    }
    if (!this.#running.delete(source)) return;
    // One that stopped or was cancelled says so where it is shown.
    if (status.state === 'done' && status.changes) {
      this.#changes = {
        songs: (this.#changes?.songs ?? 0) + status.changes.songs,
        playlists: (this.#changes?.playlists ?? 0) + status.changes.playlists,
      };
    }
    if (this.#running.size > 0 || !this.#changes) return;
    this.#say(changesMessage(this.#changes));
    this.#changes = null;
  }
}
