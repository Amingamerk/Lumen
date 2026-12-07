import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { SpotifyPlayback } from '../ipc';
import SpotifyPlaybackControl from './SpotifyPlaybackControl.svelte';

function open(status: SpotifyPlayback) {
  const onconnect = vi.fn();
  const ondisconnect = vi.fn();
  const onwebplayback = vi.fn();
  render(SpotifyPlaybackControl, {
    status,
    webPlayback: true,
    onwebplayback,
    onconnect,
    ondisconnect,
  });
  const box = screen.getByRole('region', { name: 'Spotify playback' });
  return { onconnect, ondisconnect, box };
}

describe('SpotifyPlaybackControl', () => {
  it('offers to connect a separate playback account when none is connected', async () => {
    const { onconnect, box } = open({ revision: 0, connected: false, problem: null, paused: null });

    expect(within(box).getByText('Not connected')).toBeTruthy();
    expect(within(box).getByText(/Use a separate free Spotify account, never your main one/)).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Connect' })).toBeTruthy();
    expect(within(box).queryByRole('button', { name: 'Disconnect' })).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('checkbox'));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));
    expect(onconnect).toHaveBeenCalledTimes(1);
  });

  it('shows the playback account connected and asks before it disconnects', async () => {
    const { ondisconnect, box } = open({ revision: 0, connected: true, problem: null, paused: null });

    expect(within(box).getByText('Connected')).toBeTruthy();
    expect(within(box).queryByText(/Use a separate free Spotify account/)).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(box).getByRole('button', { name: 'Yes, disconnect' }));

    expect(ondisconnect).toHaveBeenCalledTimes(1);
  });

  it('offers to log in again when playback is paused for a login', async () => {
    const { onconnect, box } = open({
      revision: 0,
      connected: true,
      problem: null,
      paused: { kind: 'login' },
    });

    expect(within(box).getByText('Spotify playback is paused. Log in again to use it.')).toBeTruthy();
    await fireEvent.click(within(box).getByRole('button', { name: 'Log in again' }));
    expect(onconnect).toHaveBeenCalledTimes(1);
  });

  it('says when the pause runs out', () => {
    const untilMs = new Date(2026, 10, 30, 14, 5).getTime();
    const { box } = open({
      revision: 0,
      connected: true,
      problem: null,
      paused: { kind: 'until', untilMs },
    });
    // The page's text has its spaces folded, and some locales use special ones.
    const time = new Date(untilMs)
      .toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
      .replace(/\s+/g, ' ');

    expect(within(box).getByText(`Spotify playback paused until ${time}`)).toBeTruthy();
  });

  it('says why playback is off', () => {
    const { box } = open({ revision: 0, connected: true, problem: null, paused: { kind: 'history' } });

    expect(within(box).getByText('Spotify playback is off: Lumen cannot keep its pacing history.')).toBeTruthy();
  });

  it('says why a login came to nothing', () => {
    const { box } = open({ revision: 0, connected: true, problem: 'That account looks like Spotify Premium.', paused: null });

    expect(within(box).getByText('That account looks like Spotify Premium.')).toBeTruthy();
    expect(within(box).getByText('Connected')).toBeTruthy();
  });

  it('sends nothing when the notice is cancelled or escaped', async () => {
    const { onconnect, box } = open({ revision: 0, connected: false, problem: null, paused: null });

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();

    expect(onconnect).not.toHaveBeenCalled();
  });

  it('logs a connected account in again without the notice', async () => {
    const { onconnect, box } = open({
      revision: 0,
      connected: true,
      problem: null,
      paused: { kind: 'login' },
    });

    await fireEvent.click(within(box).getByRole('button', { name: 'Log in again' }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(onconnect).toHaveBeenCalledOnce();
  });
});
