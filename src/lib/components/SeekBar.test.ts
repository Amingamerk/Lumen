import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { deferred } from '../testing';
import SeekBar from './SeekBar.svelte';

const DURATION = 201_000;
const POSITION = 65_000;

interface OpenProps {
  positionMs?: number;
  durationMs?: number;
  disabled?: boolean;
  onseek?: (positionMs: number) => Promise<unknown>;
}

function open(overrides: OpenProps = {}) {
  const onseek = overrides.onseek ?? vi.fn(async () => undefined);
  render(SeekBar, {
    positionMs: POSITION,
    durationMs: DURATION,
    disabled: false,
    ...overrides,
    onseek,
  });
  const slider = () => screen.getByRole<HTMLInputElement>('slider', { name: 'Seek' });
  return { onseek, slider };
}

describe('SeekBar', () => {
  it('shows where the track is, how long it is, and a slider between the two', () => {
    const { slider } = open();

    expect(slider().min).toBe('0');
    expect(slider().max).toBe(String(DURATION));
    expect(slider().value).toBe(String(POSITION));
    expect(slider().getAttribute('aria-valuetext')).toBe('1:05 of 3:21');
    expect(screen.getByText('1:05')).toBeTruthy();
    expect(screen.getByText('3:21')).toBeTruthy();
  });

  it('fills the bar as far as the thumb is', async () => {
    const { slider } = open({ positionMs: 30_000, durationMs: 120_000 });
    expect(slider().style.getPropertyValue('--fill')).toBe('25%');

    await fireEvent.input(slider(), { target: { value: '60000' } });

    expect(slider().style.getPropertyValue('--fill')).toBe('50%');
  });

  it('leaves the bar empty when there is no duration', () => {
    const { slider } = open({ positionMs: 0, durationMs: 0, disabled: true });

    expect(slider().style.getPropertyValue('--fill')).toBe('0%');
  });

  it('cannot be dragged while disabled', () => {
    const { slider } = open({ disabled: true });

    expect(slider().disabled).toBe(true);
  });

  it('moves the thumb during a drag without seeking yet', async () => {
    const onseek = vi.fn(async () => undefined);
    const { slider } = open({ onseek });

    await fireEvent.input(slider(), { target: { value: '30000' } });

    expect(slider().value).toBe('30000');
    expect(slider().getAttribute('aria-valuetext')).toBe('0:30 of 3:21');
    expect(onseek).not.toHaveBeenCalled();
  });

  it('seeks once, where the thumb was let go, when the drag ends', async () => {
    const onseek = vi.fn(async () => undefined);
    const { slider } = open({ onseek });

    await fireEvent.input(slider(), { target: { value: '30000' } });
    await fireEvent.input(slider(), { target: { value: '60000' } });
    await fireEvent.change(slider(), { target: { value: '60000' } });

    expect(onseek).toHaveBeenCalledTimes(1);
    expect(onseek).toHaveBeenCalledWith(60_000);
  });

  it('lets go of a drag that is cancelled', async () => {
    const { onseek, slider } = open();
    await fireEvent.input(slider(), { target: { value: '90000' } });

    await fireEvent.pointerCancel(slider());

    expect(slider().value).toBe(String(POSITION));
    expect(onseek).not.toHaveBeenCalled();
  });

  it('lets go of a drag when the slider loses focus', async () => {
    const { onseek, slider } = open();
    await fireEvent.input(slider(), { target: { value: '90000' } });

    await fireEvent.blur(slider());

    expect(slider().value).toBe(String(POSITION));
    expect(onseek).not.toHaveBeenCalled();
  });

  it('holds the thumb at the seek until Rust answers it', async () => {
    const reply = deferred<unknown>();
    const { slider } = open({ onseek: () => reply.promise });
    await fireEvent.input(slider(), { target: { value: '90000' } });
    await fireEvent.change(slider(), { target: { value: '90000' } });

    expect(slider().value).toBe('90000');
    expect(slider().getAttribute('aria-valuetext')).toBe('1:30 of 3:21');

    reply.resolve(null);

    await waitFor(() => expect(slider().value).toBe(String(POSITION)));
  });
});
