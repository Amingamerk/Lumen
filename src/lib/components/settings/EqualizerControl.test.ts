import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../../testing';
import { AudioSettingsStore } from '../../stores/audioSettings.svelte';
import EqualizerControl from './EqualizerControl.svelte';

async function open() {
  const bridge = fakeBridge();
  const store = new AudioSettingsStore(bridge);
  await store.connect();
  render(EqualizerControl, {
    get equalizer() {
      return store.equalizer;
    },
    onchange: (next) => void store.setEqualizer(next),
  });
  return { bridge, store };
}

const slider = (name: string) => screen.getByRole<HTMLInputElement>('slider', { name });

describe('EqualizerControl', () => {
  it('shows a switch, a preset list, Reset and six band sliders from -12 to +12 dB', async () => {
    await open();
    expect(screen.getByRole<HTMLInputElement>('switch', { name: 'Equalizer' }).checked).toBe(false);
    expect(screen.getByRole<HTMLSelectElement>('combobox', { name: 'Preset' }).value).toBe('Flat');
    expect(
      Array.from(screen.getByRole<HTMLSelectElement>('combobox', { name: 'Preset' }).options).map(
        (option) => option.value,
      ),
    ).toEqual([
      'Flat',
      'Acoustic',
      'Bass Booster',
      'Classical',
      'Electronic',
      'Hip-Hop',
      'Pop',
      'Rock',
      'Treble Booster',
      'Vocal Booster',
      'Custom',
    ]);
    expect(screen.getByRole('button', { name: 'Reset' })).toBeTruthy();
    for (const band of ['60 Hz', '150 Hz', '400 Hz', '1 kHz', '2.4 kHz', '15 kHz']) {
      const range = slider(band);
      expect(range.min).toBe('-12');
      expect(range.max).toBe('12');
    }
    const note = (document.body.textContent ?? '').replace(/\s+/g, ' ');
    expect(note).toContain('YouTube Music, SoundCloud and matched Spotify tracks');
    expect(note).toContain("not to Spotify's own web player");
  });

  it('switches the equalizer on and off through Rust', async () => {
    const { bridge, store } = await open();
    await fireEvent.click(screen.getByRole('switch', { name: 'Equalizer' }));
    await waitFor(() => expect(store.equalizer?.enabled).toBe(true));
    expect(bridge.commands).toEqual([
      ['setEqualizer', { enabled: true, preset: 'Flat', bands: [0, 0, 0, 0, 0, 0] }],
    ]);
  });

  it('applies a preset', async () => {
    const { bridge, store } = await open();
    const select = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Preset' });
    await fireEvent.change(select, { target: { value: 'Rock' } });
    await waitFor(() => expect(store.equalizer?.preset).toBe('Rock'));
    expect(store.equalizer?.bands).toEqual([5, 3, -2, -1, 3, 5]);
    expect(bridge.commands.at(-1)).toEqual([
      'setEqualizer',
      { enabled: false, preset: 'Rock', bands: [5, 3, -2, -1, 3, 5] },
    ]);
    expect(slider('60 Hz').value).toBe('5');
  });

  it('turns the preset into Custom when a slider is dragged', async () => {
    const { store } = await open();
    await fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), {
      target: { value: 'Pop' },
    });
    await waitFor(() => expect(store.equalizer?.preset).toBe('Pop'));

    await fireEvent.input(slider('1 kHz'), { target: { value: '7' } });
    await waitFor(() => expect(store.equalizer?.preset).toBe('Custom'));
    expect(store.equalizer?.bands).toEqual([-1.5, 1.5, 4, 7, 1, -1.5]);
    expect(screen.getByRole<HTMLSelectElement>('combobox', { name: 'Preset' }).value).toBe(
      'Custom',
    );
    expect(slider('1 kHz').getAttribute('aria-valuetext')).toBe('+7 dB');
  });

  it('resets every band to Flat', async () => {
    const { store } = await open();
    await fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), {
      target: { value: 'Bass Booster' },
    });
    await waitFor(() => expect(store.equalizer?.preset).toBe('Bass Booster'));
    await fireEvent.click(screen.getByRole('button', { name: 'Reset' }));
    await waitFor(() => expect(store.equalizer?.preset).toBe('Flat'));
    expect(store.equalizer?.bands).toEqual([0, 0, 0, 0, 0, 0]);
    expect(screen.getByRole<HTMLSelectElement>('combobox', { name: 'Preset' }).value).toBe('Flat');
  });

  it('draws the curve through the bands and moves it with the sliders', async () => {
    const { store } = await open();
    const curve = () => screen.getByTestId('eq-curve').querySelector('.eq-line')?.getAttribute('d');
    const flat = curve();
    expect(flat).toContain('50');
    await fireEvent.input(slider('60 Hz'), { target: { value: '12' } });
    await waitFor(() => expect(store.equalizer?.bands[0]).toBe(12));
    expect(curve()).not.toBe(flat);
    expect(curve()?.startsWith('M 0 0')).toBe(true);
  });

  it('puts the switch back when Rust refuses the change', async () => {
    const { bridge, store } = await open();
    bridge.failCommands = 'the library is not open';
    await fireEvent.click(screen.getByRole('switch', { name: 'Equalizer' }));
    await waitFor(() => expect(store.error).toBe('the library is not open'));
    expect(store.equalizer?.enabled).toBe(false);
    expect(screen.getByRole<HTMLInputElement>('switch', { name: 'Equalizer' }).checked).toBe(
      false,
    );
  });
});
