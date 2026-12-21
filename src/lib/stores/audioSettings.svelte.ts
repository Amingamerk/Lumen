import type { AudioDevice, Bridge } from '../ipc';
import { FailableStore } from './base.svelte';

/**
 * Local libmpv audio preferences owned by Rust: loudness normalization and
 * audio output device selection.
 */
export class AudioSettingsStore extends FailableStore {
  /** `null` until Rust has answered. */
  loudnessNormalization = $state.raw<boolean | null>(null);
  /** Active libmpv `audio-device` name, or `null` until Rust has answered. */
  audioDevice = $state.raw<string | null>(null);
  /** Devices reported by libmpv (`audio-device-list`). */
  audioDevices = $state.raw<AudioDevice[]>([]);

  readonly #bridge: Bridge;
  #loudnessChanges = 0;
  #deviceChanges = 0;

  constructor(bridge: Bridge) {
    super();
    this.#bridge = bridge;
  }

  /** Subscribes to device updates and loads the current settings once. */
  async connect(): Promise<() => void> {
    const loudnessSeq = this.#loudnessChanges;
    const deviceSeq = this.#deviceChanges;
    let stop = () => {};
    try {
      stop = await this.#bridge.onAudioDeviceChanged((name) => {
        this.#deviceChanges += 1;
        this.audioDevice = name;
      });
      const [loudness, device, devices] = await Promise.all([
        this.#bridge.getLoudnessNormalization(),
        this.#bridge.getAudioDevice(),
        this.#bridge.getAudioDevices(),
      ]);
      if (loudnessSeq === this.#loudnessChanges) this.loudnessNormalization = loudness;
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
