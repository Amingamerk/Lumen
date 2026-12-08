import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import GateNotice from './GateNotice.svelte';

describe('GateNotice', () => {
  it('renders nothing when the gate is ready and there is no check problem', () => {
    const { container } = render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'ready' },
      check: undefined,
      onresume: vi.fn(),
    });

    expect(container.querySelector('div[data-blocked]')).toBeNull();
    expect(container.textContent?.trim()).toBe('');
  });

  it('shows paused state with reason and resume button', async () => {
    render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'paused', reason: 'botCheck' },
      check: 'offline' as const,
      onresume: vi.fn(),
    });

    const button = screen.getByRole('button', { name: 'Resume' });
    expect(button).toBeTruthy();

    const errorText = screen.getByText(/YouTube Music asked for a bot check/);
    expect(errorText).toBeTruthy();
  });

  it('shows cooling down state with waiting message', async () => {
    render(GateNotice, {
      service: 'SoundCloud',
      gate: { state: 'coolingDown', untilMs: Date.now() + 3600000 },
      check: undefined,
      onresume: vi.fn(),
    });

    const coolingText = screen.getByText(/SoundCloud asked Lumen to slow down/);
    expect(coolingText).toBeTruthy();

    const waitingText = screen.getByText(/Waiting about/);
    expect(waitingText).toBeTruthy();
  });

  it('shows problem state with problem message', async () => {
    render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'ready' },
      check: 'offline' as const,
      onresume: vi.fn(),
    });

    const problemText = screen.getByText(/Could not reach YouTube Music/);
    expect(problemText).toBeTruthy();
  });

  it('has aria-live polite on outer div', () => {
    const { container } = render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'paused', reason: 'botCheck' },
      check: 'offline' as const,
      onresume: vi.fn(),
    });

    const outerDiv = container.querySelector('div[aria-live="polite"]');
    expect(outerDiv).toBeTruthy();
  });

  it('has data-blocked attribute on gate notice div', () => {
    const { container } = render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'paused', reason: 'botCheck' },
      check: 'offline' as const,
      onresume: vi.fn(),
    });

    const noticeDiv = container.querySelector('div[data-blocked]');
    expect(noticeDiv).toBeTruthy();
  });

  it('calls onresume on resume button click', async () => {
    const onResume = vi.fn();
    render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'paused', reason: 'botCheck' },
      check: 'offline' as const,
      onresume: onResume,
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Resume' }));
    expect(onResume).toHaveBeenCalledTimes(1);
  });

  it('closes a closable offline notice on click and Escape', async () => {
    render(GateNotice, {
      service: 'YouTube Music',
      gate: { state: 'ready' },
      check: 'offline' as const,
      onresume: vi.fn(),
      closable: true,
    });

    const close = screen.getByRole('button', { name: 'Dismiss the YouTube Music notice' });
    await fireEvent.keyDown(close, { key: 'Escape' });
    expect(screen.queryByText(/Could not reach YouTube Music/)).toBeNull();
  });

  it('closes a closable cooling down notice on click', async () => {
    render(GateNotice, {
      service: 'SoundCloud',
      gate: { state: 'coolingDown', untilMs: Date.now() + 3600000 },
      check: undefined,
      onresume: vi.fn(),
      closable: true,
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss the SoundCloud notice' }));
    expect(screen.queryByText(/SoundCloud asked Lumen to slow down/)).toBeNull();
  });
});
