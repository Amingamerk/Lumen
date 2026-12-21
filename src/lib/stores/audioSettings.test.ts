import { describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { AudioSettingsStore } from './audioSettings.svelte';

describe('audio settings store', () => {
  it('subscribes before loading settings and mirrors device changes', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);

    const disconnect = await store.connect();
    expect(bridge.calls).toEqual([
      'onAudioDeviceChanged',
      'getLoudnessNormalization',
      'getEqualizer',
      'getCrossfade',
      'getAudioDevice',
      'getAudioDevices',
    ]);
    expect(store.loudnessNormalization).toBe(false);
    expect(store.audioDevice).toBe('auto');
    expect(store.audioDevices.length).toBeGreaterThan(0);

    bridge.emitAudioDevice('wasapi/{headphones}');
    expect(store.audioDevice).toBe('wasapi/{headphones}');

    disconnect();
    expect(bridge.playerListeners).toBe(0);
  });

  it('persists loudness normalization and device selection through Rust', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);
    await store.connect();

    await store.setLoudnessNormalization(true);
    expect(store.loudnessNormalization).toBe(true);
    expect(bridge.commands).toContainEqual(['setLoudnessNormalization', true]);

    await store.setAudioDevice('wasapi/{speakers}');
    expect(store.audioDevice).toBe('wasapi/{speakers}');
    expect(bridge.commands).toContainEqual(['setAudioDevice', 'wasapi/{speakers}']);
  });
});

describe('audio settings store equalizer', () => {
  const rock = { enabled: true, preset: 'Rock', bands: [5, 3, -2, -1, 3, 5] };

  it('loads the saved equalizer and persists changes through Rust', async () => {
    const bridge = fakeBridge();
    bridge.equalizer = { ...rock };
    const store = new AudioSettingsStore(bridge);
    await store.connect();
    expect(store.equalizer).toEqual(rock);

    await store.setEqualizer({ ...rock, bands: [40, -40, 0, 0, 0, 0] });
    expect(store.equalizer?.bands).toEqual([12, -12, 0, 0, 0, 0]);
    expect(bridge.equalizer.bands).toEqual([12, -12, 0, 0, 0, 0]);
  });

  it('sends one edit at a time and only the newest of those that wait', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);
    await store.connect();
    const first = store.setEqualizer({ ...rock, bands: [1, 0, 0, 0, 0, 0] });
    void store.setEqualizer({ ...rock, bands: [2, 0, 0, 0, 0, 0] });
    const last = store.setEqualizer({ ...rock, bands: [3, 0, 0, 0, 0, 0] });
    expect(store.equalizer?.bands[0]).toBe(3);
    await Promise.all([first, last]);
    expect(bridge.commands.map(([, eq]) => (eq as typeof rock).bands[0])).toEqual([1, 3]);
    expect(store.equalizer?.bands[0]).toBe(3);
  });

  it('sends a drag at most about ten times a second, shows every step, and sends the last value', async () => {
    vi.useFakeTimers();
    try {
      const bridge = fakeBridge();
      const store = new AudioSettingsStore(bridge);
      await store.connect();
      const edits: Promise<void>[] = [];
      for (let step = 1; step <= 9; step += 1) {
        edits.push(store.setEqualizer({ ...rock, bands: [step, 0, 0, 0, 0, 0] }));
        // The screen follows at once, whatever was sent.
        expect(store.equalizer?.bands[0]).toBe(step);
        await vi.advanceTimersByTimeAsync(10);
      }
      await vi.advanceTimersByTimeAsync(300);
      await Promise.all(edits);
      const sent = bridge.commands.map(([, eq]) => (eq as typeof rock).bands[0]);
      expect(sent[0]).toBe(1);
      expect(sent.at(-1)).toBe(9);
      expect(sent.length).toBeLessThanOrEqual(3);
      expect(store.equalizer?.bands[0]).toBe(9);
    } finally {
      vi.useRealTimers();
    }
  });

  it('goes back to what Rust confirmed when it refuses an edit', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);
    await store.connect();
    bridge.failCommands = 'the library is not open';
    await store.setEqualizer(rock);
    expect(store.error).toBe('the library is not open');
    expect(store.equalizer).toEqual({ enabled: false, preset: 'Flat', bands: [0, 0, 0, 0, 0, 0] });
  });
});

describe('audio settings store races', () => {
  it('keeps a device event that arrives while getAudioDevice is in flight', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);
    let release: (name: string) => void = () => {};
    let asked = false;
    bridge.getAudioDevice = () =>
      new Promise<string>((resolve) => {
        asked = true;
        release = resolve;
      });

    const connecting = store.connect();
    await vi.waitFor(() => expect(asked).toBe(true));
    bridge.emitAudioDevice('wasapi/{newer}');
    release('auto');
    await connecting;

    expect(store.audioDevice).toBe('wasapi/{newer}');
  });
});

describe('audio settings store crossfade', () => {
  it('loads the saved crossfade and persists changes through Rust', async () => {
    const bridge = fakeBridge();
    bridge.crossfadeSecs = 6;
    const store = new AudioSettingsStore(bridge);
    expect(store.crossfadeSecs).toBeNull();
    await store.connect();
    expect(store.crossfadeSecs).toBe(6);

    await store.setCrossfadeSecs(9);
    expect(store.crossfadeSecs).toBe(9);
    expect(bridge.crossfadeSecs).toBe(9);
    expect(bridge.commands).toContainEqual(['setCrossfade', 9]);
  });

  it('shows what Rust applied, held to 0 through 12 seconds', async () => {
    const bridge = fakeBridge();
    const store = new AudioSettingsStore(bridge);
    await store.connect();

    await store.setCrossfadeSecs(40);
    expect(store.crossfadeSecs).toBe(12);
    await store.setCrossfadeSecs(0);
    expect(store.crossfadeSecs).toBe(0);
  });

  it('keeps what it had when Rust refuses', async () => {
    const bridge = fakeBridge();
    bridge.crossfadeSecs = 4;
    const store = new AudioSettingsStore(bridge);
    await store.connect();

    bridge.failCommands = 'the library is not open';
    await store.setCrossfadeSecs(8);

    expect(store.crossfadeSecs).toBe(4);
    expect(store.error).toBe('the library is not open');
  });
});
