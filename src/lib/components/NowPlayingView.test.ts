import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { appStores, fakeBridge, playerState } from '../testing';
import NowPlayingView from './NowPlayingView.svelte';

describe('NowPlayingView', () => {
  it('renders the view with Up next and Related tabs, and closes', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState();
    const { player, queue } = appStores(bridge);
    player.state = bridge.snapshotState;
    const onclose = vi.fn();

    render(NowPlayingView, { props: { player, queue, onclose } });

    expect(screen.getByRole('dialog', { name: 'Now playing view' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Up next' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Related' })).toBeTruthy();
    expect(screen.getByText('Harbor Lights')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Close now playing view' }));
    expect(onclose).toHaveBeenCalledOnce();

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onclose).toHaveBeenCalledTimes(2);
  });

  it('switches to the Related tab', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState();
    const { player, queue } = appStores(bridge);
    player.state = bridge.snapshotState;

    render(NowPlayingView, { props: { player, queue, onclose: () => {} } });

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    expect(screen.getByRole('heading', { name: 'Related' })).toBeTruthy();
    expect(screen.getByText('No related tracks')).toBeTruthy();
  });
});
