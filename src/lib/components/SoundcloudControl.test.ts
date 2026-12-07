import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { SoundcloudStatus } from '../ipc';
import SoundcloudControl from './SoundcloudControl.svelte';

function status(overrides: Partial<SoundcloudStatus> = {}): SoundcloudStatus {
  return {
    revision: 1,
    account: 'disconnected',
    name: null,
    checking: false,
    problem: null,
    gate: { state: 'ready' },
    ...overrides,
  };
}

function open(current: SoundcloudStatus) {
  const onlogin = vi.fn();
  const ondisconnect = vi.fn();
  const oncheck = vi.fn();
  const onresume = vi.fn();
  render(SoundcloudControl, { status: current, onlogin, ondisconnect, oncheck, onresume });
  const box = screen.getByRole('region', { name: 'SoundCloud' });
  return { onlogin, ondisconnect, oncheck, onresume, box };
}

describe('SoundcloudControl', () => {
  it('offers to connect when the SoundCloud account is signed out', async () => {
    const { onlogin, box } = open(status());

    expect(within(box).getByText('Disconnected')).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Connect' })).toBeTruthy();
    expect(within(box).queryByRole('button', { name: 'Check again' })).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to SoundCloud' }));
    expect(onlogin).toHaveBeenCalledTimes(1);
  });

  it('offers to log in again when the session expired', async () => {
    const { onlogin, box } = open(status({ account: 'expired' }));

    expect(within(box).getByText('Expired')).toBeTruthy();
    expect(within(box).getByText(/Session expired, log in again/)).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Log in again' })).toBeTruthy();

    await fireEvent.click(within(box).getByRole('button', { name: 'Log in again' }));
    expect(onlogin).toHaveBeenCalledTimes(1);
  });

  it('labels a checking sign-in and offers no way to go on in it', () => {
    const { box } = open(status({ account: 'connected', checking: true, name: null }));

    expect(within(box).getByText('Checking')).toBeTruthy();
    expect(within(box).queryByRole('button', { name: 'Check again' })).toBeNull();
    expect(within(box).queryByRole('button', { name: 'Connect' })).toBeNull();
  });

  it('offers to check again while a connected sign-in is still being named', async () => {
    const { oncheck, box } = open(status({ account: 'connected', name: null }));

    expect(within(box).getByText('Connected')).toBeTruthy();
    const check = within(box).getByRole('button', { name: 'Check again' });

    await fireEvent.click(check);
    expect(oncheck).toHaveBeenCalledTimes(1);
  });

  it('leaves a signed-in account with a known name alone to be taken', async () => {
    const { ondisconnect, box } = open(status({ account: 'connected', name: 'Mira Sol', problem: null }));

    expect(within(box).getByText('Connected as Mira Sol')).toBeTruthy();
    expect(within(box).queryByRole('button', { name: 'Check again' })).toBeNull();
    expect(within(box).getByRole('button', { name: 'Disconnect' })).toBeTruthy();

    await fireEvent.click(within(box).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(box).getByRole('button', { name: 'Yes, disconnect' }));

    expect(ondisconnect).toHaveBeenCalledTimes(1);
  });

  it('offers to resume when the gate paused the service', async () => {
    const { onresume, box } = open(
      status({ account: 'connected', name: 'Mira Sol', problem: null, gate: { state: 'paused', reason: 'botCheck' } }),
    );

    expect(within(box).getByRole('button', { name: 'Resume' })).toBeTruthy();

    await fireEvent.click(within(box).getByRole('button', { name: 'Resume' }));
    expect(onresume).toHaveBeenCalledTimes(1);
  });

  it('sends nothing when the notice is cancelled or escaped', async () => {
    const { onlogin, box } = open(status());

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Connect' }));
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();

    expect(onlogin).not.toHaveBeenCalled();
  });

  it('logs an expired account in without the notice', async () => {
    const { onlogin, box } = open(status({ account: 'expired' }));

    await fireEvent.click(within(box).getByRole('button', { name: 'Log in again' }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(onlogin).toHaveBeenCalledOnce();
  });
});
