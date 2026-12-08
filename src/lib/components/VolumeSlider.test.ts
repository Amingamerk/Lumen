import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { deferred } from '../testing';
import VolumeSlider from './VolumeSlider.svelte';

interface OpenProps {
  volume?: number;
  disabled?: boolean;
  onvolume?: (volume: number) => Promise<unknown>;
}

function open(overrides: OpenProps = {}) {
  const onvolume = overrides.onvolume ?? vi.fn(async () => undefined);
  render(VolumeSlider, { volume: 80, disabled: false, ...overrides, onvolume });
  const slider = () => screen.getByRole<HTMLInputElement>('slider', { name: 'Volume' });
  return { onvolume, slider };
}

describe('VolumeSlider', () => {
  it('shows the volume as a slider between 0 and 100', () => {
    const { slider } = open();

    expect(slider().min).toBe('0');
    expect(slider().max).toBe('100');
    expect(slider().value).toBe('80');
    expect(slider().getAttribute('aria-valuetext')).toBe('80%');
  });

  it('fills the bar as far as the volume', () => {
    const { slider } = open();

    expect(slider().style.getPropertyValue('--fill')).toBe('80%');
  });

  it('cannot be dragged while disabled', () => {
    const { slider } = open({ disabled: true });

    expect(slider().disabled).toBe(true);
  });

  it('sends the dragged volume as a number', async () => {
    const onvolume = vi.fn(async () => undefined);
    const { slider } = open({ onvolume });

    await fireEvent.input(slider(), { target: { value: '35' } });

    expect(onvolume).toHaveBeenCalledWith(35);
    expect(slider().getAttribute('aria-valuetext')).toBe('35%');
  });

  it('holds the dragged value until the change is answered', async () => {
    const reply = deferred<unknown>();
    const onvolume = vi.fn(() => reply.promise);
    const { slider } = open({ onvolume });

    await fireEvent.input(slider(), { target: { value: '20' } });

    expect(slider().getAttribute('aria-valuetext')).toBe('20%');

    reply.resolve(null);

    await waitFor(() => expect(slider().getAttribute('aria-valuetext')).toBe('80%'));
  });

  it('sends only the newest volume while one call is in flight', async () => {
    const reply = deferred<unknown>();
    const onvolume = vi.fn(() => reply.promise);
    const { slider } = open({ onvolume });

    await fireEvent.input(slider(), { target: { value: '20' } });
    await fireEvent.input(slider(), { target: { value: '30' } });
    await fireEvent.input(slider(), { target: { value: '40' } });
    reply.resolve(null);

    await waitFor(() => expect(onvolume).toHaveBeenCalledTimes(2));
    expect(onvolume.mock.calls).toEqual([[20], [40]]);
  });
});
