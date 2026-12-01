// The global error banner, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import { appStores, fakeBridge } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const open = (name: string) => fireEvent.click(sidebar().getByRole('link', { name }));
const dismiss = () => fireEvent.click(screen.getByRole('button', { name: 'Dismiss the error' }));
const alertText = () => screen.queryByRole('alert')?.textContent ?? '';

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

  it('shows the newest error, whichever store it comes from', async () => {
    const { stores } = await openApp();

    stores.store.error = 'the first failure';
    await waitFor(() => expect(alertText()).toContain('the first failure'));

    stores.queue.error = 'a later failure';
    await waitFor(() => expect(alertText()).toContain('a later failure'));

    stores.store.error = 'the latest failure';
    await waitFor(() => expect(alertText()).toContain('the latest failure'));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
  });

  it('goes back to an error that still stands when the newer one is over', async () => {
    const { stores } = await openApp();
    stores.queue.error = 'still wrong';
    await waitFor(() => expect(alertText()).toContain('still wrong'));
    stores.account.error = 'soon over';
    await waitFor(() => expect(alertText()).toContain('soon over'));

    stores.account.error = null;

    await waitFor(() => expect(alertText()).toContain('still wrong'));
  });

  it('closes every error at once, so no older one takes its place', async () => {
    const { stores } = await openApp();
    stores.queue.error = 'older';
    await waitFor(() => expect(alertText()).toContain('older'));
    stores.account.error = 'newer';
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
