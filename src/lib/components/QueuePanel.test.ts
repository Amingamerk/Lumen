import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { appStores, fakeBridge, playerState, queueSlice } from '../testing';
import QueuePanel from './QueuePanel.svelte';

function open(overrides: Parameters<typeof playerState>[0] = {}) {
  const bridge = fakeBridge();
  bridge.snapshotState = playerState(overrides);
  const { player, queue } = appStores(bridge);
  player.state = bridge.snapshotState;
  const onclose = vi.fn();
  render(QueuePanel, { props: { player, queue, onclose } });
  return { bridge, player, queue, onclose };
}

describe('QueuePanel', () => {
  it('shows the current track and the upcoming items', async () => {
    open({
      current: {
        key: 1,
        track: {
          id: 't1',
          title: 'Harbor Lights',
          artists: ['Mira Sol', 'Juno Park'],
          album: 'Low Tide',
          durationMs: 201_000,
          hasArt: true,
          sources: [{ source: 'youtube', badge: 'YT' }],
        },
        autoplay: false,
        alone: false,
      },
      upcoming: 2,
    });

    expect(screen.getByText('Harbor Lights')).toBeTruthy();
    expect(screen.getByText('Mira Sol, Juno Park')).toBeTruthy();
    expect(await screen.findByRole('button', { name: 'Play Track 1' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Play Track 2' })).toBeTruthy();

    const headings = screen.getAllByRole('heading').map((el) => el.textContent?.trim());
    expect(headings).toEqual(['Queue', 'Now playing', 'Next up']);
  });

  it('closes when the close action is used', async () => {
    const { onclose } = open();

    await fireEvent.click(screen.getByRole('button', { name: 'Close queue' }));

    expect(onclose).toHaveBeenCalledOnce();
  });

  it('clears the upcoming queue when asked', async () => {
    const { bridge } = open({ upcoming: 3 });
    await screen.findByRole('button', { name: 'Play Track 1' });

    await fireEvent.click(screen.getByRole('button', { name: 'Clear queue' }));

    expect(bridge.commands.map(([name]) => name)).toContain('clearQueue');
  });

  it('shows history items when history is requested', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ upcoming: 1, history: 2, queueRevision: 1 });
    bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, 1, 1);
    bridge.answerHistory = (offset, limit) => queueSlice(offset, limit, 2, 1);
    const { player, queue } = appStores(bridge);
    player.state = bridge.snapshotState;
    render(QueuePanel, { props: { player, queue, onclose: () => {} } });

    await screen.findByRole('button', { name: 'Play Track 1' });
    await fireEvent.click(screen.getByRole('button', { name: 'Show history' }));

    expect(await screen.findByRole('button', { name: 'Play Track 1' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Play Track 2' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Clear queue' })).toBeNull();
  });

  it('shows an empty message when there is nothing up next', () => {
    open({ upcoming: 0, history: 0, queueRevision: 1 });

    expect(screen.getByText('Nothing up next')).toBeTruthy();
  });

  it('does not offer a history toggle when nothing has played before', async () => {
    open({ upcoming: 2, history: 0 });
    await screen.findByRole('button', { name: 'Play Track 1' });

    expect(screen.queryByRole('button', { name: 'Show history' })).toBeNull();
  });
});

describe('QueuePanel, saving as a playlist', () => {
  const current = queueSlice(0, 1, 1, 1).items[0];
  const playing = { key: 9, track: current.track, autoplay: false, alone: false };
  const offered = () => screen.queryByRole('button', { name: 'Save as playlist' });

  function panel(overrides: Parameters<typeof playerState>[0]) {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState(overrides);
    const { player, queue } = appStores(bridge);
    player.state = bridge.snapshotState;
    const onsave = vi.fn();
    render(QueuePanel, { props: { player, queue, onclose: () => {}, onsave } });
    return { onsave };
  }

  it('is offered for songs that come next', async () => {
    const { onsave } = panel({ upcoming: 2 });

    await fireEvent.click(screen.getByRole('button', { name: 'Save as playlist' }));

    expect(onsave).toHaveBeenCalledOnce();
  });

  it('is offered for a song with nothing after it', () => {
    panel({ current: playing, upcoming: 0 });

    expect(offered()).toBeTruthy();
  });

  it('is not offered for an empty queue', () => {
    panel({ current: null, upcoming: 0 });

    expect(offered()).toBeNull();
  });

  it('is not offered in the history view', async () => {
    panel({ current: playing, upcoming: 1, history: 2, queueRevision: 1 });

    await fireEvent.click(screen.getByRole('button', { name: 'Show history' }));

    expect(offered()).toBeNull();
  });
});
