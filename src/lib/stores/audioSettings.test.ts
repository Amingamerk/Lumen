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
