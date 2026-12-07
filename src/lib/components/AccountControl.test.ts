import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { AccountStatus, ServiceStatus } from '../ipc';
import AccountControl from './AccountControl.svelte';

function open(status: AccountStatus, check: ServiceStatus['check'] = 'verified', gate: ServiceStatus['gate'] = { state: 'ready' }) {
  const onsignin = vi.fn();
  const ondisconnect = vi.fn();
  const onresume = vi.fn();
  render(AccountControl, {
    status,
    youtube: { revision: 1, gate, check },
    onsignin,
    ondisconnect,
    onresume,
  });
  const box = screen.getByRole('region', { name: 'YouTube Music' });
  return { onsignin, ondisconnect, onresume, box };
}

describe('AccountControl', () => {
  it('names the YouTube Music account and its session state', () => {
    const { box } = open('connected');

    expect(within(box).getByRole('heading', { name: 'YouTube Music' })).toBeTruthy();
    expect(within(box).getByText('Verified')).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Sign in again' })).toBeTruthy();
  });

  it('labels the session checking while Rust looks after the stored one', () => {
    const { box } = open('connected', 'checking');

    expect(within(box).getByText('Checking')).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Sign in again' })).toBeTruthy();
  });

  it('asks to log in again when the stored session expired', async () => {
    const { onsignin, box } = open('expired');

    expect(within(box).getByText('Expired')).toBeTruthy();
    expect(within(box).getByText('Session expired, log in again.')).toBeTruthy();

    await fireEvent.click(within(box).getByRole('button', { name: 'Log in again' }));
    expect(onsignin).toHaveBeenCalledTimes(1);
  });

  it('offers to sign in when the account is signed out and nothing to disconnect', async () => {
    const { onsignin, box } = open('disconnected');

    expect(within(box).getByText('Disconnected')).toBeTruthy();
    expect(within(box).getByRole('button', { name: 'Sign in' })).toBeTruthy();
    expect(within(box).queryByRole('button', { name: 'Disconnect' })).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Sign in' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to YouTube Music' }));
    expect(onsignin).toHaveBeenCalledTimes(1);
  });

  it('asks before it disconnects and only on the second answer', async () => {
    const { ondisconnect, box } = open('connected');

    await fireEvent.click(within(box).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(box).getByRole('button', { name: 'Yes, disconnect' }));

    expect(ondisconnect).toHaveBeenCalledTimes(1);
  });

  it('keeps the question open for a Cancel to abandon the disconnect', async () => {
    const { ondisconnect, box } = open('connected');

    await fireEvent.click(within(box).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(box).getByRole('button', { name: 'Cancel' }));

    expect(ondisconnect).not.toHaveBeenCalled();
    expect(within(box).getByRole('button', { name: 'Disconnect' })).toBeTruthy();
  });

  it('offers to resume when the gate paused the service', async () => {
    const { onresume, box } = open('connected', 'verified', { state: 'paused', reason: 'botCheck' });

    expect(within(box).getByRole('button', { name: 'Resume' })).toBeTruthy();

    await fireEvent.click(within(box).getByRole('button', { name: 'Resume' }));
    expect(onresume).toHaveBeenCalledTimes(1);
  });

  it('sends nothing when the notice is cancelled or escaped', async () => {
    const { onsignin, box } = open('disconnected');

    await fireEvent.click(within(box).getByRole('button', { name: 'Sign in' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).toBeNull();

    await fireEvent.click(within(box).getByRole('button', { name: 'Sign in' }));
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();

    expect(onsignin).not.toHaveBeenCalled();
  });

  it.each([
    ['connected', 'Sign in again'],
    ['expired', 'Log in again'],
  ] as const)('signs a %s account in without the notice', async (status, name) => {
    const { onsignin, box } = open(status);

    await fireEvent.click(within(box).getByRole('button', { name }));

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(onsignin).toHaveBeenCalledOnce();
  });
});
