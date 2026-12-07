import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SoundcloudStatus } from './lib/ipc';
import { appStores, fakeBridge, soundcloudStatus } from './lib/testing';

/** The account controls live only on the settings page. */
async function openSettings() {
  const nav = within(screen.getByRole('navigation', { name: 'Main' }));
  await fireEvent.click(await nav.findByRole('link', { name: 'Settings' }));
}

const control = () => screen.findByRole('region', { name: 'SoundCloud' });
const buttons = (region: HTMLElement) =>
  within(region)
    .queryAllByRole('button')
    .map((button) => button.textContent?.trim());
const word = (region: HTMLElement) =>
  region.querySelector('.account-status')?.textContent?.trim();
const text = (region: HTMLElement) => region.textContent?.replace(/\s+/g, ' ') ?? '';

async function openApp(status: Partial<SoundcloudStatus> = {}) {
  const bridge = fakeBridge();
  bridge.soundcloud = soundcloudStatus(status);
  const view = render(App, { props: appStores(bridge) });
  await openSettings();
  const region = await control();
  return { ...view, bridge, region };
}

describe('soundcloud account', () => {
  it('sits on the settings page and says how to log in', async () => {
    const { bridge, region } = await openApp();

    expect(screen.getByRole('main').contains(region)).toBe(true);
    expect(screen.getByRole('navigation', { name: 'Main' }).contains(region)).toBe(false);
    expect(word(region)).toBe('Disconnected');
    expect(text(region)).toContain('Sign in with email, Google, Apple or Facebook');
    expect(buttons(region)).toEqual(['Connect']);

    await fireEvent.click(within(region).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to SoundCloud' }));

    expect(bridge.commands).toEqual([['connectSoundcloud']]);
    // Rust says when that changes anything.
    expect(word(region)).toBe('Disconnected');
  });

  it('asks before it disconnects, and Cancel keeps the account', async () => {
    const { bridge, region } = await openApp({ account: 'connected', name: 'Test Listener' });

    await fireEvent.click(within(region).getByRole('button', { name: 'Disconnect' }));

    expect(bridge.commands).toEqual([]);
    await fireEvent.click(within(region).getByRole('button', { name: 'Cancel' }));
    expect(within(region).getByRole('button', { name: 'Disconnect' })).toBeTruthy();
    expect(bridge.commands).toEqual([]);
  });

  it('says who is connected and disconnects on request', async () => {
    const { bridge, region } = await openApp({ account: 'connected', name: 'Test Listener' });

    expect(word(region)).toBe('Connected');
    expect(text(region)).toContain('Connected as Test Listener');
    expect(text(region)).not.toContain('Sign in with email, Google, Apple or Facebook');
    expect(buttons(region)).toEqual(['Disconnect']);

    await fireEvent.click(within(region).getByRole('button', { name: 'Disconnect' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Yes, disconnect' }));

    expect(bridge.commands).toEqual([['disconnectSoundcloud']]);
  });

  it('follows Rust and drops an older answer', async () => {
    const { bridge, region } = await openApp();

    bridge.emitSoundcloud(
      soundcloudStatus({ revision: 3, account: 'connected', checking: true }),
    );
    await waitFor(() => expect(word(region)).toBe('Checking'));
    expect(buttons(region)).toEqual(['Disconnect']);

    bridge.emitSoundcloud(
      soundcloudStatus({ revision: 4, account: 'connected', name: 'Test Listener' }),
    );
    await waitFor(() => expect(text(region)).toContain('Connected as Test Listener'));

    bridge.emitSoundcloud(soundcloudStatus({ revision: 2 }));
    await new Promise((done) => setTimeout(done));
    expect(word(region)).toBe('Connected');
  });

  it('asks an expired account to log in again', async () => {
    const { bridge, region } = await openApp({ account: 'expired' });

    expect(word(region)).toBe('Expired');
    expect(text(region)).toContain('Session expired, log in again');
    expect(text(region)).toContain('Sign in with email, Google, Apple or Facebook');
    expect(buttons(region)).toEqual(['Log in again', 'Disconnect']);

    await fireEvent.click(within(region).getByRole('button', { name: 'Log in again' }));

    expect(bridge.commands).toEqual([['connectSoundcloud']]);
  });

  it('offers to check again when nobody is named yet, and says why', async () => {
    const problem = 'Lumen could not reach SoundCloud';
    const { bridge, region } = await openApp({ account: 'connected', problem });

    expect(text(region)).toContain(problem);
    await fireEvent.click(within(region).getByRole('button', { name: 'Check again' }));

    expect(bridge.commands).toEqual([['checkSoundcloud']]);
  });

  it('gives a cool-down with no button to cut it short', async () => {
    const gate = { state: 'coolingDown', untilMs: Date.now() + 120_000 } as const;

    const { region } = await openApp({ account: 'connected', gate });

    expect(text(region)).toContain('SoundCloud asked Lumen to slow down');
    expect(buttons(region)).toEqual(['Disconnect']);
  });

  it('names SoundCloud in a pause and resumes only when asked', async () => {
    const gate = { state: 'paused', reason: 'botCheck' } as const;
    const { bridge, region } = await openApp({ account: 'connected', gate });

    expect(text(region)).toContain('SoundCloud asked for a bot check');
    expect(text(region)).not.toContain('YouTube');
    expect(buttons(region)).toEqual(['Resume', 'Disconnect']);
    expect(bridge.commands).toEqual([]);

    await fireEvent.click(within(region).getByRole('button', { name: 'Resume' }));

    expect(bridge.commands).toEqual([['resumeSoundcloud']]);
  });

  it('shows an alert when a command fails', async () => {
    const { bridge, region } = await openApp();
    bridge.failCommands = 'the window failed';

    await fireEvent.click(within(region).getByRole('button', { name: 'Connect' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to SoundCloud' }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('the window failed');
  });

  it('stops listening when the app closes', async () => {
    const { bridge, unmount } = await openApp();
    await waitFor(() => expect(bridge.soundcloudListeners).toBe(1));

    unmount();

    await waitFor(() => expect(bridge.soundcloudListeners).toBe(0));
  });
});
