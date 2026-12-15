import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import type { PlayerState } from '../ipc';
import { appStores, fakeBridge, playerState } from '../testing';
import { MiniPlayerStore } from '../stores/miniPlayer.svelte';
import MiniPlayer from './MiniPlayer.svelte';

function open(state: PlayerState | null = null) {
  const bridge = fakeBridge();
  bridge.miniPlayer = true;
  const { player } = appStores(bridge);
  const mini = new MiniPlayerStore(bridge);
  player.state = state;
  render(MiniPlayer, { player, mini });
  const region = () => within(screen.getByRole('region', { name: 'Mini player' }));
  const button = (name: string) => region().getByRole<HTMLButtonElement>('button', { name });
  return { bridge, player, mini, region, button };
}

describe('MiniPlayer', () => {
  it('offers nothing to play before anything plays', () => {
    const { region, button } = open();

    expect(region().getByText('Nothing is playing')).toBeTruthy();
    for (const name of ['Previous', 'Play', 'Next']) expect(button(name).disabled).toBe(true);
    expect(region().getByRole<HTMLInputElement>('slider', { name: 'Seek' }).disabled).toBe(true);
    expect(button('Full window').disabled).toBe(false);
  });

  it('shows the song and its artists, and pauses while it plays', () => {
    const { region, button } = open(playerState());

    expect(region().getByText('Harbor Lights')).toBeTruthy();
    expect(region().getByText('Mira Sol, Juno Park')).toBeTruthy();
    expect(button('Pause').disabled).toBe(false);
    expect(region().getByRole<HTMLInputElement>('slider', { name: 'Seek' }).disabled).toBe(false);
  });

  it('says why nothing is heard yet in place of the artists', async () => {
    const { player, region } = open(playerState({ status: 'loading' }));

    expect(region().getByText('Loading…')).toBeTruthy();
    player.state = playerState({ status: 'error' });
    await waitFor(() => expect(region().getByText('Could not play')).toBeTruthy());
  });

  it('says when Rust could not do what it was asked', async () => {
    const { mini, region } = open(playerState());

    mini.error = 'Could not give the full window back';
    await waitFor(() => expect(region().getByText('Could not give the full window back')).toBeTruthy());
    expect(region().queryByText('Mira Sol, Juno Park')).toBeNull();
  });

  it('asks Rust to play, pause and change songs', async () => {
    const { bridge, button } = open(playerState({ canNext: true, canPrevious: true }));

    await fireEvent.click(button('Pause'));
    await fireEvent.click(button('Next'));
    await fireEvent.click(button('Previous'));

    expect(bridge.commands).toEqual([['togglePlay'], ['nextTrack'], ['previousTrack']]);
  });

  it('asks Rust for the full window', async () => {
    const { bridge, mini, button } = open(playerState());

    await fireEvent.click(button('Full window'));

    expect(bridge.commands).toContainEqual(['setMiniPlayer', false]);
    await waitFor(() => expect(mini.on).toBe(false));
  });

  it('moves the window from a press on its background, not on a control', async () => {
    const { bridge, region, button } = open(playerState());

    await fireEvent.pointerDown(button('Pause'), { button: 0 });
    await fireEvent.pointerDown(region().getByText('Harbor Lights'), { button: 2 });
    expect(bridge.commands).not.toContainEqual(['dragMiniPlayer']);

    await fireEvent.pointerDown(region().getByText('Harbor Lights'), { button: 0 });
    expect(bridge.commands).toContainEqual(['dragMiniPlayer']);
  });
});
