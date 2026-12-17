import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { appStores, fakeBridge, playerState, queueSlice } from '../testing';
import NowPlayingView from './NowPlayingView.svelte';

function open(onclose = () => {}) {
  const bridge = fakeBridge();
  bridge.snapshotState = playerState();
  const { player, queue, library } = appStores(bridge);
  player.state = bridge.snapshotState;
  const view = render(NowPlayingView, { props: { player, queue, library, onclose } });
  return { bridge, player, queue, library, view };
}

describe('NowPlayingView', () => {
  it('renders the view with Up next and Related tabs, and closes', async () => {
    const onclose = vi.fn();
    open(onclose);

    const dialog = screen.getByRole('dialog', { name: 'Now playing view' });
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(screen.getByRole('tab', { name: 'Up next' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Related' })).toBeTruthy();
    expect(screen.getByText('Harbor Lights')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Close now playing view' }));
    expect(onclose).toHaveBeenCalledOnce();

    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(onclose).toHaveBeenCalledTimes(2);
  });

  it('puts the focus on the close button, and gives it back when closed', async () => {
    const opener = document.createElement('button');
    document.body.append(opener);
    opener.focus();
    const { view } = open();

    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close now playing view' }));

    view.unmount();
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it('switches to the Related tab via click and arrow keys with proper ARIA tabpanel', async () => {
    open();

    const upNextTab = screen.getByRole('tab', { name: 'Up next' });
    const relatedTab = screen.getByRole('tab', { name: 'Related' });
    expect(upNextTab.getAttribute('aria-selected')).toBe('true');
    expect(upNextTab.getAttribute('tabindex')).toBe('0');
    expect(relatedTab.getAttribute('tabindex')).toBe('-1');

    await fireEvent.keyDown(upNextTab, { key: 'ArrowRight' });
    expect(relatedTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(relatedTab);
    expect(screen.getByRole('tabpanel', { name: 'Related' })).toBeTruthy();
    expect(screen.getByText('No related tracks')).toBeTruthy();

    await fireEvent.keyDown(relatedTab, { key: 'ArrowLeft' });
    expect(upNextTab.getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('tabpanel', { name: 'Up next' })).toBeTruthy();
  });

  it('jumps to a queue entry when a row is clicked', async () => {
    const { bridge } = open();
    const firstTitle = queueSlice(0, 1, 3).items[0].track.title;

    const rowBtn = await screen.findByRole('button', { name: `Play ${firstTitle}` });
    await fireEvent.click(rowBtn);

    expect(bridge.commands).toContainEqual(['jumpToQueueEntry', queueSlice(0, 1, 3).items[0].key]);
  });

  it('loads its own window of the queue, with the panel closed', async () => {
    const { bridge, queue } = open();

    expect(await screen.findByText(queueSlice(0, 1, 3).items[0].track.title)).toBeTruthy();
    expect(bridge.queueRequests[0]).toMatchObject({ offset: 0 });
    // The panel's window is left alone.
    expect(queue.slice).toBeNull();
  });

  it('shows and flips the like of the playing song through the library', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState();
    const id = bridge.snapshotState.current?.track.id ?? '';
    bridge.likedIds = [id];
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });

    const heart = screen.getByRole('button', { name: /^Like Harbor Lights/ });
    await waitFor(() => expect(heart.getAttribute('aria-pressed')).toBe('true'));

    await fireEvent.click(heart);

    await waitFor(() => expect(bridge.likedIds).toEqual([]));
  });
});
