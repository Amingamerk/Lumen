import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { PlayerState, TrackRow } from '../ipc';
import { appStores, fakeBridge, playerState, tracks } from '../testing';
import PlayerBar from './PlayerBar.svelte';

function open(
  state: PlayerState | null = null,
  queueOpen = false,
  nowPlaying: { nowPlayingOpen?: boolean; ontogglenowplaying?: () => void; withAudioSettings?: boolean } = {},
) {
  const bridge = fakeBridge();
  const { player, library, audioSettings } = appStores(bridge);
  player.state = state;
  audioSettings.audioDevice = bridge.audioDevice;
  audioSettings.audioDevices = bridge.audioDevices;
  const ontogglequeue = vi.fn();
  const { withAudioSettings, ...rest } = nowPlaying;
  const view = render(PlayerBar, {
    player,
    library,
    audioSettings: withAudioSettings ? audioSettings : undefined,
    queueOpen,
    ontogglequeue,
    ...rest,
  });
  const bar = () => within(screen.getByRole('region', { name: 'Player' }));
  const button = (name: string) => bar().getByRole<HTMLButtonElement>('button', { name });
  const slider = (name: string) => bar().getByRole<HTMLInputElement>('slider', { name });
  return { bridge, player, audioSettings, ontogglequeue, view, bar, button, slider };
}

const twoSources: TrackRow = {
  ...tracks()[0],
  sources: [
    { source: 'youtube', badge: 'YT' },
    { source: 'soundcloud', badge: 'SC' },
  ],
};

describe('PlayerBar', () => {
  it('offers nothing to play before Rust has said anything', () => {
    const { button, slider, bar } = open();

    expect(bar().getByText('Nothing is playing')).toBeTruthy();
    for (const name of ['Shuffle', 'Previous', 'Play', 'Next', 'Repeat']) {
      expect(button(name).disabled).toBe(true);
    }
    expect(slider('Seek').disabled).toBe(true);
    expect(slider('Volume').disabled).toBe(true);
    expect(bar().queryByText('Loading…')).toBeNull();
  });

  it('shows the song and its artists, and pauses while it plays', () => {
    const { button, bar } = open(playerState());

    expect(bar().getByText('Harbor Lights')).toBeTruthy();
    expect(bar().getByText('Mira Sol, Juno Park')).toBeTruthy();
    expect(button('Pause')).toBeTruthy();
    expect(bar().queryByText('Nothing is playing')).toBeNull();
    expect(button('Pause').disabled).toBe(false);
  });

  it('labels the transport by the status Rust reports', async () => {
    const { player, button, bar } = open(playerState());

    player.state = playerState({ status: 'paused' });
    await waitFor(() => expect(button('Play')).toBeTruthy());

    player.state = playerState({ status: 'loading' });
    await waitFor(() => expect(bar().getByText('Loading…')).toBeTruthy());
    expect(button('Pause')).toBeTruthy();

    player.state = playerState({ status: 'reconnecting' });
    await waitFor(() => expect(bar().getByText('Reconnecting…')).toBeTruthy());
  });

  it('waits without a seek bar while a stream is on its way', async () => {
    const { player, slider } = open(playerState());
    expect(slider('Seek').disabled).toBe(false);

    player.state = playerState({ status: 'loading' });
    await waitFor(() => expect(slider('Seek').disabled).toBe(true));
  });

  it('sends the transport commands to the player', async () => {
    const { bridge, button } = open(playerState());

    await fireEvent.click(button('Pause'));
    await fireEvent.click(button('Previous'));
    await fireEvent.click(button('Next'));

    expect(bridge.commands).toEqual([['togglePlay'], ['previousTrack'], ['nextTrack']]);
  });

  it('leaves Previous and Next dead when the queue has no neighbour', async () => {
    const { bridge, button } = open(playerState({ canNext: false, canPrevious: false }));

    expect(button('Previous').disabled).toBe(false);
    expect(button('Previous').getAttribute('aria-disabled')).toBe('true');
    expect(button('Next').getAttribute('aria-disabled')).toBe('true');

    await fireEvent.click(button('Previous'));
    await fireEvent.click(button('Next'));

    expect(bridge.commands).toEqual([]);
  });

  it('shows shuffle and repeat as pressed and cycles them', async () => {
    const { bridge, button } = open(playerState({ shuffle: true, repeat: 'all' }));

    expect(button('Shuffle').getAttribute('aria-pressed')).toBe('true');
    expect(button('Repeat all').getAttribute('aria-pressed')).toBe('true');

    await fireEvent.click(button('Shuffle'));
    await fireEvent.click(button('Repeat all'));

    expect(bridge.commands).toEqual([['toggleShuffle'], ['cycleRepeat']]);
  });

  it('names the repeat mode it is in', async () => {
    const { player, button } = open(playerState({ repeat: 'one' }));
    expect(button('Repeat one').getAttribute('aria-pressed')).toBe('true');

    player.state = playerState({ repeat: 'off' });
    await waitFor(() => expect(button('Repeat').getAttribute('aria-pressed')).toBe('false'));
  });

  it('names the one service a song plays from', () => {
    const { bar } = open(playerState({ service: 'soundcloud' }));

    expect(bar().getByText('From SoundCloud')).toBeTruthy();
  });

  it('offers each source when a song can play from more than one', async () => {
    const { bridge, bar } = open(
      playerState({
        service: 'soundcloud',
        current: { key: 1, track: twoSources, autoplay: false, alone: false },
      }),
    );

    const group = bar().getByRole('group', { name: 'Source' });
    const youtube = within(group).getByRole('button', { name: /^Play from YouTube\sMusic$/ });
    const soundcloud = within(group).getByRole('button', { name: 'Play from SoundCloud' });
    expect(youtube.getAttribute('aria-pressed')).toBe('false');
    expect(soundcloud.getAttribute('aria-pressed')).toBe('true');

    await fireEvent.click(youtube);

    expect(bridge.commands).toEqual([['switchSource', 'youtube']]);
  });

  it('offers a retry only after playback failed', async () => {
    const { bridge, player, button, bar } = open(playerState({ status: 'error' }));

    expect(bar().getByText('Could not play')).toBeTruthy();
    await fireEvent.click(button('Try again'));
    expect(bridge.commands).toEqual([['togglePlay']]);

    player.state = playerState({ status: 'playing' });
    await waitFor(() => expect(bar().queryByText('Try again')).toBeNull());
  });

  it('keeps like and radio off a local file', async () => {
    const local: TrackRow = { ...tracks()[0], sources: [] };
    const { player, bar } = open(
      playerState({ current: { key: 1, track: local, autoplay: false, alone: false } }),
    );

    expect(bar().queryByRole('button', { name: /^Like / })).toBeNull();
    expect(bar().queryByRole('button', { name: /^Start radio from / })).toBeNull();

    player.state = playerState();
    await waitFor(() => expect(bar().getByRole('button', { name: 'Like Harbor Lights' })).toBeTruthy());
  });

  it('says whether the Queue is open and toggles it', async () => {
    const first = open(null, false);
    expect(first.button('Queue').getAttribute('aria-expanded')).toBe('false');

    await fireEvent.click(first.button('Queue'));
    expect(first.ontogglequeue).toHaveBeenCalledTimes(1);

    first.view.unmount();
    const second = open(null, true);
    expect(second.button('Queue').getAttribute('aria-expanded')).toBe('true');
  });

  it('offers no now playing view until there is one to open', () => {
    const { bar } = open(playerState());

    expect(bar().queryByRole('button', { name: 'Now playing view' })).toBeNull();
  });

  it('toggles the now playing view and says whether it is open', async () => {
    const ontogglenowplaying = vi.fn();
    const { button } = open(playerState(), false, { nowPlayingOpen: true, ontogglenowplaying });

    expect(button('Now playing view').getAttribute('aria-pressed')).toBe('true');
    await fireEvent.click(button('Now playing view'));

    expect(ontogglenowplaying).toHaveBeenCalledTimes(1);
  });

  it('shows outward arrows when the now playing view is closed and inward when open', () => {
    const closed = open(playerState(), false, { nowPlayingOpen: false, ontogglenowplaying: vi.fn() });
    expect(closed.button('Now playing view').querySelector('[data-icon="arrows-out"]')).not.toBeNull();
    closed.view.unmount();

    const opened = open(playerState(), false, { nowPlayingOpen: true, ontogglenowplaying: vi.fn() });
    expect(opened.button('Now playing view').querySelector('[data-icon="arrows-in"]')).not.toBeNull();
  });

  it('puts like and radio beside the song, and queue, playback tools and volume at the right end', () => {
    const { button, slider } = open(playerState());
    const order = [
      button('Like Harbor Lights'),
      button('Start radio from Harbor Lights'),
      button('Shuffle'),
      slider('Seek'),
      button('Queue'),
      button('Playback tools'),
      slider('Volume'),
    ];

    for (let i = 1; i < order.length; i += 1) {
      const after = order[i - 1].compareDocumentPosition(order[i]);
      expect(after & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
  });

  it('starts a radio from the current song', async () => {
    const { bridge, button } = open(playerState());

    await fireEvent.click(button('Start radio from Harbor Lights'));

    expect(bridge.commands).toEqual([['startRadio', tracks()[0].id]]);
  });

  it('manages the sleep timer via playback tools and shows a pill only while active', async () => {
    const { bridge, player, bar, button } = open(playerState());
    expect(bar().queryByRole('button', { name: /^Sleep timer/ })).toBeNull();

    await fireEvent.click(button('Playback tools'));
    const tools = screen.getByRole('menu', { name: 'Playback tools' });
    await fireEvent.click(within(tools).getByRole('menuitem', { name: 'Sleep timer' }));

    const sleepMenu = screen.getByRole('menu', { name: 'Sleep timer' });
    await fireEvent.click(within(sleepMenu).getByRole('menuitem', { name: '30 minutes' }));
    expect(bridge.commands).toEqual([['setSleepTimer', { kind: 'duration', minutes: 30 }]]);
    await waitFor(() => expect(player.sleepTimer.kind).toBe('until'));

    // Active sleep timer pill appears on the bar and opens the sleep timer menu directly.
    const pill = bar().getByRole('button', { name: /^Sleep timer: until / });
    await fireEvent.click(pill);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'End of current track' }));
    expect(bridge.commands.at(-1)).toEqual(['setSleepTimer', { kind: 'endOfTrack' }]);

    await waitFor(() => expect(bar().getByRole('button', { name: 'Sleep timer: end of track' })).toBeTruthy());
    await fireEvent.click(button('Sleep timer: end of track'));
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Turn off' }));
    expect(bridge.commands.at(-1)).toEqual(['setSleepTimer', { kind: 'off' }]);
    await waitFor(() => expect(bar().queryByRole('button', { name: /^Sleep timer/ })).toBeNull());
  });

  it('switches audio output devices and toggles loudness normalization from playback tools', async () => {
    const { bridge, button } = open(playerState(), false, { withAudioSettings: true });

    await fireEvent.click(button('Playback tools'));
    const tools = screen.getByRole('menu', { name: 'Playback tools' });
    await fireEvent.click(within(tools).getByRole('menuitem', { name: 'Audio output: Autoselect device' }));

    const devices = await screen.findByRole('menu', { name: 'Audio output device' });
    await fireEvent.click(within(devices).getByRole('menuitem', { name: 'Headphones (USB DAC)' }));
    expect(bridge.commands).toEqual([['setAudioDevice', 'wasapi/{headphones}']]);

    await fireEvent.click(button('Playback tools'));
    const toolsAgain = screen.getByRole('menu', { name: 'Playback tools' });
    expect(within(toolsAgain).getByRole('menuitem', { name: 'Audio output: Headphones (USB DAC)' })).toBeTruthy();
    await fireEvent.click(within(toolsAgain).getByRole('menuitem', { name: 'Loudness normalization' }));
    expect(bridge.commands.at(-1)).toEqual(['setLoudnessNormalization', true]);
  });

  it('marks Playback tools expanded only while its own menu is open', async () => {
    const { button } = open(playerState(), false, { withAudioSettings: true });
    expect(button('Playback tools').getAttribute('aria-expanded')).toBe('false');

    await fireEvent.click(button('Playback tools'));
    expect(button('Playback tools').getAttribute('aria-expanded')).toBe('true');

    const tools = screen.getByRole('menu', { name: 'Playback tools' });
    await fireEvent.click(within(tools).getByRole('menuitem', { name: 'Sleep timer' }));
    await screen.findByRole('menu', { name: 'Sleep timer' });
    expect(button('Playback tools').getAttribute('aria-expanded')).toBe('false');
  });

  it('names an unplugged saved device, and opens the device menu before the refresh answers', async () => {
    const { bridge, audioSettings, button } = open(playerState(), false, { withAudioSettings: true });
    audioSettings.audioDevice = 'wasapi/{unplugged}';
    let answer: (devices: typeof bridge.audioDevices) => void = () => {};
    bridge.getAudioDevices = () =>
      new Promise((resolve) => {
        answer = resolve;
      });

    await fireEvent.click(button('Playback tools'));
    const tools = screen.getByRole('menu', { name: 'Playback tools' });
    await fireEvent.click(
      within(tools).getByRole('menuitem', { name: 'Audio output: wasapi/{unplugged}' }),
    );

    // Cached devices show at once, the saved one included.
    const devices = screen.getByRole('menu', { name: 'Audio output device' });
    expect(within(devices).getByRole('menuitem', { name: 'wasapi/{unplugged}' })).toBeTruthy();
    expect(within(devices).getByRole('menuitem', { name: 'Headphones (USB DAC)' })).toBeTruthy();

    answer([{ name: 'auto', description: 'Autoselect device' }]);
    await waitFor(() =>
      expect(
        within(screen.getByRole('menu', { name: 'Audio output device' })).queryByRole('menuitem', {
          name: 'Headphones (USB DAC)',
        }),
      ).toBeNull(),
    );
  });
});
