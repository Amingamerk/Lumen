import type { AudioDevice, Bridge, Equalizer } from '../ipc';
import { FailableStore } from './base.svelte';

/**
 * The shortest time between two equalizer sends. Every send restarts mpv's audio
 * filter chain and writes the setting, so a slider drag is sent about ten times a
 * second at most; the screen still follows every step.
 */
const EQUALIZER_SEND_INTERVAL_MS = 90;

/**
 * Local libmpv audio preferences owned by Rust: loudness normalization, the
 * six-band equalizer, the crossfade and audio output device selection.
 */
export class AudioSettingsStore extends FailableStore {
  /** `null` until Rust has answered. */
  loudnessNormalization = $state.raw<boolean | null>(null);
  /** `null` until Rust has answered. Moves at once while a band is dragged. */
  equalizer = $state.raw<Equalizer | null>(null);
  /** Seconds of crossfade, 0 when off; `null` until Rust has answered. */
  crossfadeSecs = $state.raw<number | null>(null);
  /** Active libmpv `audio-device` name, or `null` until Rust has answered. */
  audioDevice = $state.raw<string | null>(null);
  /** Devices reported by libmpv (`audio-device-list`). */
  audioDevices = $state.raw<AudioDevice[]>([]);

  readonly #bridge: Bridge;
  #loudnessChanges = 0;
  #equalizerChanges = 0;
  #crossfadeChanges = 0;
  /** What Rust last confirmed; the screen goes back to it when Rust refuses a change. */
  #confirmedEqualizer: Equalizer | null = null;
  /** The newest edit that is not sent yet: a drag sends at most one at a time. */
  #pendingEqualizer: Equalizer | null = null;
  #flushing: Promise<void> | null = null;
  /** When the last equalizer edit was sent, to space the next one from it. */
  #lastEqualizerSend = 0;
  #deviceChanges = 0;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Subscribes to device updates and loads the current settings once. */
  async connect(): Promise<() => void> {
    const loudnessSeq = this.#loudnessChanges;
    const deviceSeq = this.#deviceChanges;
    const equalizerSeq = this.#equalizerChanges;
    const crossfadeSeq = this.#crossfadeChanges;
    let stop = () => {};
    try {
      stop = await this.#bridge.onAudioDeviceChanged((name) => {
        this.#deviceChanges += 1;
        this.audioDevice = name;
      });
      const [loudness, equalizer, crossfade, device, devices] = await Promise.all([
        this.#bridge.getLoudnessNormalization(),
        this.#bridge.getEqualizer(),
        this.#bridge.getCrossfade(),
        this.#bridge.getAudioDevice(),
        this.#bridge.getAudioDevices(),
      ]);
      if (loudnessSeq === this.#loudnessChanges) this.loudnessNormalization = loudness;
      if (equalizerSeq === this.#equalizerChanges) {
        this.#confirmedEqualizer = equalizer;
        this.equalizer = equalizer;
      }
      if (crossfadeSeq === this.#crossfadeChanges) this.crossfadeSecs = crossfade;
      if (deviceSeq === this.#deviceChanges) this.audioDevice = device;
      this.audioDevices = devices;
    } catch (error) {
      this.fail(error);
    }
    return () => stop();
  }

  /** Re-reads the live device list from libmpv (for example when opening the picker). */
  async refreshDevices(): Promise<void> {
    try {
      this.audioDevices = await this.#bridge.getAudioDevices();
    } catch (error) {
      this.fail(error);
    }
  }

  async setLoudnessNormalization(enabled: boolean): Promise<void> {
    this.#loudnessChanges += 1;
    try {
      this.loudnessNormalization = await this.#bridge.setLoudnessNormalization(enabled);
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }

  /**
   * Shows the edit at once and sends it. While one edit is on its way, or sent less than
   * {@link EQUALIZER_SEND_INTERVAL_MS} ago, a newer one waits and only the newest goes
   * next, so dragging a slider never queues up stale values and the last value always
   * arrives. A refused edit puts back what Rust last confirmed.
   */
  setEqualizer(next: Equalizer): Promise<void> {
    this.#equalizerChanges += 1;
    this.equalizer = next;
    this.#pendingEqualizer = next;
    this.#flushing ??= this.#flushEqualizer().finally(() => {
      this.#flushing = null;
    });
    return this.#flushing;
  }

  async #flushEqualizer(): Promise<void> {
    while (this.#pendingEqualizer) {
      // Edits that come in while this waits replace the pending one.
      const wait = this.#lastEqualizerSend + EQUALIZER_SEND_INTERVAL_MS - Date.now();
      if (wait > 0) await new Promise<void>((resolve) => setTimeout(resolve, wait));
      const next = this.#pendingEqualizer;
      if (!next) break;
      this.#pendingEqualizer = null;
      this.#lastEqualizerSend = Date.now();
      try {
        const applied = await this.#bridge.setEqualizer(next);
        this.#confirmedEqualizer = applied;
        if (!this.#pendingEqualizer) this.equalizer = applied;
        this.error = null;
      } catch (error) {
        this.#pendingEqualizer = null;
        this.equalizer = this.#confirmedEqualizer;
        this.fail(error);
      }
    }
  }

  /**
   * Saves the crossfade, whole seconds from 0 (off) to 12. The screen keeps what it had
   * if Rust refuses.
   */
  async setCrossfadeSecs(secs: number): Promise<void> {
    const changes = ++this.#crossfadeChanges;
    try {
      const applied = await this.#bridge.setCrossfade(secs);
      // A newer change decides what the screen shows.
      if (changes === this.#crossfadeChanges) this.crossfadeSecs = applied;
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }

  async setAudioDevice(name: string): Promise<void> {
    this.#deviceChanges += 1;
    try {
      this.audioDevice = await this.#bridge.setAudioDevice(name);
      this.error = null;
    } catch (error) {
      this.fail(error);
    }
  }
}
