import { describeError, setFailure } from '../errors';
import { subscribeAll } from './base.svelte';
import type {
  Bridge,
  PlayerPosition,
  PlayerState,
  QueuePlacement,
  SleepTimerMode,
  SleepTimerState,
  SourceKind,
  TrackLyrics,
  TrackRow,
} from '../ipc';

/** How long the player bar says that an ad was skipped. */
const AD_NOTICE_MS = 6000;
/** How long a short confirmation, such as "Added to the queue", stays. */
const INFO_NOTICE_MS = 4000;
/** How long one with something to press stays, once nothing holds it. */
const ACTION_NOTICE_MS = 8000;

/** What a notice offers to do, such as taking back what was just done. */
export interface NoticeAction {
  label: string;
  run: () => void;
}

/** Something to tell the user. A new object each time it should be said. */
export interface Notice {
  message: string;
  /**
   * A refused command is over with the next one; a failure with the failed
   * state; a confirmation (`info`) after a few seconds; a `standing` one,
   * said once by Rust or another store, stays until it is dismissed.
   */
  from: 'command' | 'playback' | 'info' | 'standing';
  action?: NoticeAction;
}

/**
 * A read-only mirror of the player Rust owns. A command changes nothing here:
 * the answer arrives as an event.
 */
export class PlayerStore {
  state = $state.raw<PlayerState | null>(null);
  /** The clock, which moves without a new `state`. */
  positionMs = $state.raw(0);
  /** Why mirroring could not start, if it could not. */
  error = $state.raw<string | null>(null);
  failedAt = $state.raw(0);
  notice = $state.raw<Notice | null>(null);
  /** Rust has just left a Spotify song because of an ad: true for a few seconds. */
  adSkipped = $state.raw(false);
  /** Rust-owned sleep timer state, mirrored via `sleep-timer-changed`. */
  sleepTimer = $state.raw<SleepTimerState>({ kind: 'off' });

  readonly #bridge: Bridge;
  #adTimer: ReturnType<typeof setTimeout> | undefined;
  #infoTimer: ReturnType<typeof setTimeout> | undefined;
  /** The notice the pointer or the keyboard is on. */
  #held: Notice | null = null;
  /** A failure an offer stands over; it comes back when the offer goes. */
  #covered: Notice | null = null;
  // `state` again, outside the reactive graph, for ordering what arrives.
  #revision = -1;
  /** The playback failure already given notice of. */
  #failure: string | null = null;
  /** The song already given notice of: skipped, or moved to its match. */
  #skipped: string | null = null;

  constructor(bridge: Bridge) {
    this.#bridge = bridge;
  }

  /** Starts mirroring. Resolves with a function that stops it. */
  async connect(): Promise<() => void> {
    const stops: (() => void)[] = [];
    try {
      // Listen first, so a change made while the snapshot is in flight still arrives.
      let timerHeard = false;
      await subscribeAll(stops, [
        this.#bridge.onPlayerChanged((state) => this.#apply(state)),
        this.#bridge.onPlayerPosition((position) => this.#tick(position)),
        this.#bridge.onSpotifyAdSkipped(() => this.#sayAdSkipped()),
        this.#bridge.onSleepTimerChanged((timer) => {
          timerHeard = true;
          this.sleepTimer = timer;
        }),
      ]);
      const [state, timer] = await Promise.all([
        this.#bridge.getPlayerState(),
        this.#bridge.getSleepTimer(),
      ]);
      // What an event has already said is at least as new as this answer.
      if (state.revision > this.#revision) this.#apply(state);
      if (!timerHeard) this.sleepTimer = timer;
    } catch (error) {
      setFailure(this, error);
    }
    return () => {
      stops.forEach((stop) => stop());
      clearTimeout(this.#infoTimer);
      this.#endAdNotice();
    };
  }

  playHitPage(id: string, position: number, trackId: string, source?: SourceKind, album?: string) {
    return this.#send(() => this.#bridge.playHitPage(id, position, trackId, source, album));
  }

  playSearchResult(trackId: string, source?: SourceKind) {
    return this.#send(() => this.#bridge.playSearchResult(trackId, source));
  }

  togglePlay() {
    // Trying again after a failure: its notice is over, and if it fails again,
    // say so again.
    if (this.state?.status === 'error') {
      this.#failure = null;
      if (this.notice?.from === 'playback') this.notice = null;
      if (this.#covered?.from === 'playback') this.#covered = null;
    }
    return this.#send(() => this.#bridge.togglePlay());
  }

  /** Goes on with the current song from another service. Rust answers with an event. */
  switchSource(source: SourceKind) {
    return this.#send(() => this.#bridge.switchSource(source));
  }

  next() {
    return this.#send(() => this.#bridge.nextTrack());
  }

  previous() {
    return this.#send(() => this.#bridge.previousTrack());
  }

  seek(positionMs: number) {
    return this.#send(() => this.#bridge.seek(positionMs));
  }

  seekBy(deltaMs: number) {
    return this.#send(() => this.#bridge.seekBy(deltaMs));
  }

  setVolume(volume: number) {
    return this.#send(() => this.#bridge.setVolume(volume));
  }

  changeVolume(delta: number) {
    return this.#send(() => this.#bridge.changeVolume(delta));
  }

  /** Whether Rust accepted the move. */
  moveQueueEntry(key: number, before: number | null) {
    return this.#send(() => this.#bridge.moveQueueEntry(key, before));
  }

  /** Adds a song to the Queue. Rust answers with an event. */
  queueTrack(trackId: string, placement: QueuePlacement) {
    return this.#send(() => this.#bridge.queueTrack(trackId, placement));
  }

  /** The songs arrive as an event; what Rust says of the radio is given notice. */
  async startRadio(trackId: string) {
    let said: string | null = null;
    const started = await this.#send(async () => {
      said = await this.#bridge.startRadio(trackId);
    });
    if (started && said !== null) this.notice = { message: said, from: 'command' };
  }

  /** Plays a queue entry now; Rust answers with events. */
  jumpToQueueEntry(key: number) {
    return this.#send(() => this.#bridge.jumpToQueueEntry(key));
  }

  removeQueueEntry(key: number) {
    return this.#send(() => this.#bridge.removeQueueEntry(key));
  }

  /** Clears the Queue, and offers to put it back. */
  async clearQueue(): Promise<void> {
    let number: number | null = null;
    await this.#send(async () => {
      number = await this.#bridge.clearQueue();
    });
    if (number !== null) this.#offerQueueBack(number);
  }

  #offerQueueBack(number: number) {
    this.offer('Cleared the queue', {
      label: 'Undo',
      run: () => void this.#undoClearQueue(number),
    });
  }

  async #undoClearQueue(number: number) {
    let restored = true;
    await this.#send(async () => {
      restored = await this.#bridge.undoClearQueue(number);
    });
    if (!restored) this.say('The queue has changed since, so it was not put back');
  }

  toggleShuffle() {
    return this.#send(() => this.#bridge.toggleShuffle());
  }

  cycleRepeat() {
    return this.#send(() => this.#bridge.cycleRepeat());
  }

  setSleepTimer(mode: SleepTimerMode) {
    return this.#send(async () => {
      this.sleepTimer = await this.#bridge.setSleepTimer(mode);
    });
  }

  /** The songs like `trackId`, listed apart from the Queue. */
  getRelatedTracks(trackId: string): Promise<TrackRow[]> {
    return this.#bridge.getRelatedTracks(trackId);
  }

  /** Fetches parsed synced/plain lyrics for a track through Rust (SQLite cache + LRCLIB). */
  getLyrics(trackId: string): Promise<TrackLyrics> {
    return this.#bridge.getLyrics(trackId);
  }

  /**
   * A short confirmation. It goes by itself, and only if nothing newer replaced it.
   * A playback failure notice stays: Rust says it once, so it is not ours to overwrite.
   */
  say(message: string) {
    if (this.notice?.from === 'playback' || this.notice?.from === 'standing') return;
    // Not from under the pointer or the keyboard.
    if (this.notice !== null && this.notice === this.#held) return;
    this.#confirm({ message, from: 'info' }, INFO_NOTICE_MS);
  }

  /**
   * A confirmation with something to press. It is shown over a failure too, as
   * it answers what the user just did, and the failure comes back after it.
   */
  offer(message: string, action: NoticeAction) {
    this.#confirm({ message, from: 'info', action }, ACTION_NOTICE_MS);
  }

  /** Does what the notice offers, once. */
  act() {
    const notice = this.notice;
    if (!notice?.action) return;
    this.#end(notice);
    notice.action.run();
  }

  /** The pointer or the keyboard is on the notice, or has left it. */
  hold(held: boolean) {
    const notice = this.notice;
    if (!notice?.action) return;
    this.#held = held ? notice : null;
    clearTimeout(this.#infoTimer);
    if (!held) this.#wait(notice, ACTION_NOTICE_MS);
  }

  /** A failure to tell the user of. It stays until dismissed. */
  warn(message: string) {
    clearTimeout(this.#infoTimer);
    this.notice = { message, from: 'standing' };
  }

  dismissNotice() {
    if (this.notice?.from === 'info') this.#end(this.notice);
    else this.notice = null;
  }

  #confirm(notice: Notice, ms: number) {
    const shown = this.notice;
    // Over another confirmation, what is underneath stays as it was.
    if (shown?.from !== 'info') {
      this.#covered = shown?.from === 'playback' || shown?.from === 'standing' ? shown : null;
    }
    this.notice = notice;
    this.#held = null;
    this.#wait(notice, ms);
  }

  #wait(notice: Notice, ms: number) {
    clearTimeout(this.#infoTimer);
    this.#infoTimer = setTimeout(() => this.#end(notice), ms);
  }

  /** A confirmation is over, unless something newer replaced it. */
  #end(notice: Notice) {
    if (this.notice !== notice) return;
    clearTimeout(this.#infoTimer);
    this.notice = this.#covered;
    this.#covered = null;
  }

  async #send(command: () => Promise<void>): Promise<boolean> {
    try {
      await command();
      this.error = null;
      if (this.notice?.from === 'command') this.notice = null;
      return true;
    } catch (error) {
      this.notice = { message: describeError(error), from: 'command' };
      return false;
    }
  }

  #apply(next: PlayerState) {
    if (next.revision < this.#revision) return;
    this.#revision = next.revision;
    this.state = next;
    this.positionMs = next.positionMs;
    this.#noticeFailure(next);
    this.#noticeSkip(next);
  }

  #noticeSkip({ skipped }: PlayerState) {
    // The same song may get a new notice: it fell back, then had no match.
    const said = skipped && `${skipped.key}/${skipped.message}`;
    if (said === this.#skipped) return;
    // A notice that is over may be given again: a song can fail a second time.
    this.#skipped = said;
    if (skipped !== null) this.notice = { message: skipped.message, from: 'playback' };
  }

  #noticeFailure({ error, current }: PlayerState) {
    const failure = error === null ? null : `${current?.key}/${error}`;
    if (failure === this.#failure) return;
    this.#failure = failure;
    if (error !== null) this.notice = { message: error, from: 'playback' };
    else {
      if (this.notice?.from === 'playback') this.notice = null;
      if (this.#covered?.from === 'playback') this.#covered = null;
    }
  }

  #sayAdSkipped() {
    this.#endAdNotice();
    this.adSkipped = true;
    this.#adTimer = setTimeout(() => this.#endAdNotice(), AD_NOTICE_MS);
  }

  #endAdNotice() {
    clearTimeout(this.#adTimer);
    this.adSkipped = false;
  }

  #tick(position: PlayerPosition) {
    if (position.revision === this.#revision) this.positionMs = position.positionMs;
  }
}
