import { describe, expect, it } from 'vitest';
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
