// A short toast, naming the song, after it is queued or put in a playlist.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import { appStores, fakeBridge } from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const toast = () => document.querySelector('.toast')?.textContent ?? '';
const main = () => within(screen.getByRole('main'));

async function openResults() {
  const bridge = fakeBridge();
  bridge.accountStatus = 'connected';
  bridge.remembered = { query: '', filter: 'all', kind: 'all' };
  render(App, { props: appStores(bridge) });
  await sidebar().findByRole('link', { name: /^night shift, playlist$/i });
  await fireEvent.click(sidebar().getByRole('link', { name: 'Search' }));
  await main().findByRole('region', { name: 'Songs' });
  return bridge;
}

describe('the toast after queueing', () => {
  it('names the song put next in the queue', async () => {
    const bridge = await openResults();

    await fireEvent.click(main().getByRole('button', { name: 'Queue Harbor Lights to play next' }));

    await waitFor(() => expect(toast()).toContain('Harbor Lights'));
    expect(toast()).toContain('next');
    expect(bridge.commands).toContainEqual(['queueTrack', 't1', 'next']);
  });

  it('names the song added to the end of the queue', async () => {
    await openResults();

    await fireEvent.click(main().getByRole('button', { name: 'Add Harbor Lights to the queue' }));

    await waitFor(() => expect(toast()).toContain('Added Harbor Lights to the queue'));
  });

  it('names the song and the playlist after adding to a playlist', async () => {
    await openResults();

    await fireEvent.click(main().getByRole('button', { name: /^Add Harbor Lights to a playlist$/ }));
    await fireEvent.click(
      await within(screen.getByRole('dialog')).findByRole('button', { name: /^Night shift/ }),
    );

    await waitFor(() => expect(toast()).toContain('Harbor Lights'));
    expect(toast()).toContain('Night shift');
  });
});
