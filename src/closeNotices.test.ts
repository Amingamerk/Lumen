// Closing banners and notices, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import {
  appStores,
  fakeBridge,
  serviceStatus,
  showSearch,
  soundcloudStatus,
} from './lib/testing';

type FakeBridge = ReturnType<typeof fakeBridge>;

async function openApp(set: (bridge: FakeBridge) => void = () => {}) {
  const bridge = fakeBridge();
  set(bridge);
  const stores = appStores(bridge);
  render(App, { props: stores });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return { bridge, stores };
}

const loginNotice = () => screen.queryByText('SoundCloud needs a new login.');
const closeLogin = () =>
  screen.getByRole('button', { name: 'Dismiss the SoundCloud login notice' });
const expire = (bridge: FakeBridge) => {
  bridge.soundcloud = soundcloudStatus({ account: 'expired' });
};

describe('closing the log in again banner', () => {
  it('keeps it closed across pages without telling Rust', async () => {
    const { bridge, stores } = await openApp(expire);
    await screen.findByText('SoundCloud needs a new login.');

    await fireEvent.click(closeLogin());
    expect(loginNotice()).toBeNull();

    await showSearch();
    expect(loginNotice()).toBeNull();
    expect(bridge.commands.map(([name]) => name)).not.toContain('connectSoundcloud');
    expect(stores.soundcloud.status?.account).toBe('expired');
  });

  it('comes back when the session ends again after a new login', async () => {
    const { bridge } = await openApp(expire);
    await screen.findByText('SoundCloud needs a new login.');
    await fireEvent.click(closeLogin());

    bridge.emitSoundcloud(soundcloudStatus({ revision: 8, account: 'connected' }));
    bridge.emitSoundcloud(soundcloudStatus({ revision: 9, account: 'connected' }));
    await new Promise((done) => setTimeout(done));
    bridge.emitSoundcloud(soundcloudStatus({ revision: 10, account: 'expired' }));

    await waitFor(() => expect(loginNotice()).not.toBeNull());
  });

  it('closes with Escape from its focused button', async () => {
    await openApp(expire);
    await screen.findByText('SoundCloud needs a new login.');

    await fireEvent.keyDown(closeLogin(), { key: 'Escape' });

    expect(loginNotice()).toBeNull();
  });
});

describe('Escape', () => {
  it('closes the error banner', async () => {
    const { bridge } = await openApp();
    bridge.failNavigate = 'could not notify the window';
    await showSearch();
    await screen.findByRole('alert');

    await fireEvent.keyDown(screen.getByRole('button', { name: 'Dismiss the error' }), {
      key: 'Escape',
    });

    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('closes a toast', async () => {
    const { stores } = await openApp();
    stores.player.say('Saved');
    const close = await screen.findByRole('button', { name: 'Dismiss' });

    await fireEvent.keyDown(close, { key: 'Escape' });

    expect(screen.queryByText('Saved')).toBeNull();
  });
});

describe('the update notice', () => {
  it('stays closed for that release and returns for a newer one', async () => {
    const { bridge } = await openApp((fake) => {
      fake.availableUpdate = { version: '1.1.0' };
    });
    const close = await screen.findByRole('button', { name: 'Dismiss update notice' });
    await fireEvent.keyDown(close, { key: 'Escape' });
    const notice = () => screen.queryByRole('status', { name: 'Update available' });

    bridge.emitUpdateAvailable({ version: '1.1.0' });
    await new Promise((done) => setTimeout(done));
    expect(notice()).toBeNull();

    bridge.emitUpdateAvailable({ version: '1.2.0' });
    await waitFor(() => expect(notice()?.textContent).toContain('1.2.0'));
  });
});

describe('closing a service notice in Search', () => {
  const closeName = { name: 'Dismiss the YouTube Music notice' };

  it('keeps it closed until the cause changes, and Settings still shows it', async () => {
    const paused = { state: 'paused', reason: 'botCheck' } as const;
    const { bridge } = await openApp((fake) => {
      fake.accountStatus = 'connected';
      fake.youtubeStatus = serviceStatus({ gate: paused });
    });
    await showSearch();
    await fireEvent.click(await screen.findByRole('button', closeName));
    expect(screen.queryByText(/asked for a bot check/)).toBeNull();
    expect(bridge.commands.map(([name]) => name)).not.toContain('resumeYoutube');

    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    expect(await screen.findByText(/asked for a bot check/)).toBeTruthy();

    bridge.emitYoutube(serviceStatus({ revision: 8, gate: { state: 'ready' } }));
    await new Promise((done) => setTimeout(done));
    bridge.emitYoutube(serviceStatus({ revision: 9, gate: paused }));
    await showSearch();

    expect(await screen.findByRole('button', closeName)).toBeTruthy();
  });
});

describe('closing the library problem banner', () => {
  const closeLibrary = () =>
    screen.getByRole('button', { name: 'Dismiss the library notice' });
  const problemText = () =>
    screen.queryByText(/Lumen could not open its library/);

  it('keeps it closed across pages without changing the store and returns on a new problem', async () => {
    const { stores } = await openApp((fake) => {
      fake.problem = 'database disk image is malformed';
    });
    await fireEvent.click(screen.getByRole('link', { name: 'Library' }));
    await screen.findByText(/database disk image is malformed/);

    await fireEvent.click(closeLibrary());
    expect(problemText()).toBeNull();
    expect(stores.library.summary?.problem).toBe('database disk image is malformed');

    await showSearch();
    await fireEvent.click(screen.getByRole('link', { name: 'Library' }));
    expect(problemText()).toBeNull();

    stores.library.summary = {
      revision: 2,
      likedCount: 0,
      playedCount: 0,
      problem: 'disk I/O error',
    };
    await waitFor(() => expect(screen.queryByText(/disk I\/O error/)).not.toBeNull());
  });

  it('closes with Escape from its focused button', async () => {
    await openApp((fake) => {
      fake.problem = 'database is locked';
    });
    await fireEvent.click(screen.getByRole('link', { name: 'Library' }));
    await screen.findByText(/database is locked/);

    await fireEvent.keyDown(closeLibrary(), { key: 'Escape' });

    expect(problemText()).toBeNull();
  });
});
