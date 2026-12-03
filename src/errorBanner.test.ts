// The global error banner, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import { setFailure } from './lib/errors';
import { appStores, fakeBridge } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const open = (name: string) => fireEvent.click(sidebar().getByRole('link', { name }));
const dismiss = () => fireEvent.click(screen.getByRole('button', { name: 'Dismiss the error' }));
const alertText = () => screen.queryByRole('alert')?.textContent ?? '';

function fail(source: { error: string | null; failedAt: number }, message: string) {
  setFailure(source, message);
}

async function openApp() {
  const bridge = fakeBridge();
  const stores = appStores(bridge);
  render(App, { props: stores });
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return { bridge, stores };
}

describe('the error banner', () => {
  it('does not ask for a restart after a failed request', async () => {
    const { bridge } = await openApp();
    bridge.failNavigate = 'could not notify the window';

    await open('Search');

    await waitFor(() => expect(alertText()).toContain('could not notify the window'));
    expect(alertText()).not.toMatch(/restart/i);
  });

  it('can be closed, and shows the same failure again if it happens again', async () => {
    const { bridge } = await openApp();
    bridge.failNavigate = 'could not notify the window';
    await open('Search');
    await screen.findByRole('alert');

    await dismiss();

    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());

    await open('Search');

    await waitFor(() => expect(alertText()).toContain('could not notify the window'));
  });

  it('promotes the same error when it fails again', async () => {
    const { stores } = await openApp();

    fail(stores.store, 'the same failure');
    await waitFor(() => expect(alertText()).toContain('the same failure'));

    await open('Search');
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());

    fail(stores.queue, 'a later failure');
    await waitFor(() => expect(alertText()).toContain('a later failure'));

    fail(stores.store, 'the same failure');
    await waitFor(() => expect(alertText()).toContain('the same failure'));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
  });

  it('uses a store failure sequence after a page change and a repeated error', async () => {
    const { bridge, stores } = await openApp();
    bridge.failNavigate = 'the same failure';

    await stores.store.navigate({ view: 'search' });
    await waitFor(() => expect(alertText()).toContain('the same failure'));
    const firstFailedAt = stores.store.failedAt;

    bridge.failNavigate = null;
    await stores.store.navigate({ view: 'search' });
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());

    bridge.answerQueue = () => {
      throw 'a later failure';
    };
    await stores.queue.load(0, 20);
    await waitFor(() => expect(alertText()).toContain('a later failure'));

    bridge.failNavigate = 'the same failure';
    await stores.store.navigate({ view: 'library' });

    await waitFor(() => expect(alertText()).toContain('the same failure'));
    expect(stores.store.failedAt).toBeGreaterThan(firstFailedAt);
  });

  it('goes back to an error that still stands when the newer one is over', async () => {
    const { stores } = await openApp();
    fail(stores.queue, 'still wrong');
    await waitFor(() => expect(alertText()).toContain('still wrong'));
    fail(stores.account, 'soon over');
    await waitFor(() => expect(alertText()).toContain('soon over'));

    stores.account.error = null;

    await waitFor(() => expect(alertText()).toContain('still wrong'));
  });

  it('closes every error at once, so no older one takes its place', async () => {
    const { stores } = await openApp();
    fail(stores.queue, 'older');
    await waitFor(() => expect(alertText()).toContain('older'));
    fail(stores.account, 'newer');
    await waitFor(() => expect(alertText()).toContain('newer'));

    await dismiss();

    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('does not follow to another page', async () => {
    const { stores } = await openApp();
    stores.queue.error = 'queue unavailable';
    await screen.findByRole('alert');

    await open('Search');

    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });
});
