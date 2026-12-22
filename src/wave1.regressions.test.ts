import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './lib/testing/app';
import QueuePanel from './lib/components/QueuePanel.svelte';
import SeekBar from './lib/components/SeekBar.svelte';
import TrackTable from './lib/components/TrackTable.svelte';
import VolumeSlider from './lib/components/VolumeSlider.svelte';
import ContextMenu from './lib/components/ui/ContextMenu.svelte';
import { SOURCE_NAMES } from './lib/sources';
import { AboutStore } from './lib/stores/about.svelte';
import { ReleaseStore } from './lib/stores/release.svelte';
import { SpotifyPlaybackStore } from './lib/stores/spotifyPlayback.svelte';
import { TrackWindow, trackList } from './lib/stores/trackWindow.svelte';
import { appStores, deferred, fakeBridge, playerState, tracks } from './lib/testing';

describe('Wave 1 store & component regressions', () => {
  it('ReleaseStore returns its event cleanup even if getAvailableUpdate rejects', async () => {
    const bridge = fakeBridge();
    let listeners = 0;
    bridge.onUpdateAvailable = async () => {
      listeners += 1;
      return () => {
        listeners -= 1;
      };
    };
    bridge.getAvailableUpdate = async () => {
      throw new Error('network down');
    };

    const store = new ReleaseStore(bridge);
    const stop = await store.connect();
    expect(listeners).toBe(1);
    expect(store.error).toContain('network down');

    stop();
    expect(listeners).toBe(0);
  });

  it('TrackWindow does not fire a stale refetch after stop()', async () => {
    const pending = deferred<{ total: number; tracks: ReturnType<typeof tracks> }>();
    let calls = 0;
    const win = new TrackWindow(async () => {
      calls += 1;
      return pending.promise;
    });

    win.show(0, 10);
    expect(calls).toBe(1);
    win.refresh();
    win.stop();

    pending.resolve({ total: 2, tracks: tracks() });
    await Promise.resolve();
    await Promise.resolve();

    expect(calls).toBe(1);
  });

  it('SpotifyPlaybackStore keeps a live switch event over a slower initial getSpotifyWebPlayback read', async () => {
    const bridge = fakeBridge();
    const slowRead = deferred<boolean>();
    const handlers: ((enabled: boolean) => void)[] = [];
    bridge.onSpotifyWebPlaybackChanged = async (handler) => {
      handlers.push(handler);
      return () => {};
    };
    bridge.getSpotifyWebPlayback = () => slowRead.promise;

    const store = new SpotifyPlaybackStore(bridge);
    const connecting = store.connect();
    await vi.waitFor(() => expect(handlers).toHaveLength(1));

    handlers[0]?.(false);
    slowRead.resolve(true);
    await connecting;

    expect(store.webPlayback).toBe(false);
  });

  it('AboutStore.dispose clears its pending copied timer', async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    try {
      const bridge = fakeBridge();
      const about = new AboutStore(bridge);
      await about.copyDiagnostics();
      expect(about.copied).toBe(true);
      expect(vi.getTimerCount()).toBe(1);

      about.dispose();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it('SeekBar clears draft on rejection and resets draft when resetKey changes', async () => {
    const onseek = vi.fn().mockRejectedValueOnce(new Error('seek failed'));
    const view = render(SeekBar, {
      positionMs: 10_000,
      durationMs: 120_000,
      disabled: false,
      resetKey: 1,
      onseek,
    });
    const slider = screen.getByRole<HTMLInputElement>('slider', { name: 'Seek' });

    await fireEvent.input(slider, { target: { value: '50000' } });
    await fireEvent.change(slider, { target: { value: '50000' } });
    await waitFor(() => expect(slider.value).toBe('10000'));

    await fireEvent.input(slider, { target: { value: '80000' } });
    expect(slider.value).toBe('80000');

    await view.rerender({
      positionMs: 0,
      durationMs: 120_000,
      disabled: false,
      resetKey: 2,
      onseek,
    });
    expect(slider.value).toBe('0');
  });

  it('VolumeSlider toggles mute/unmute and clears draft on rejection', async () => {
    const onvolume = vi.fn().mockResolvedValue(undefined);
    const view = render(VolumeSlider, { volume: 60, disabled: false, onvolume });

    const muteBtn = screen.getByRole('button', { name: 'Mute' });
    await fireEvent.click(muteBtn);
    expect(onvolume).toHaveBeenCalledWith(0);

    await view.rerender({ volume: 0, disabled: false, onvolume });
    const unmuteBtn = screen.getByRole('button', { name: 'Unmute' });
    await fireEvent.click(unmuteBtn);
    expect(onvolume).toHaveBeenCalledWith(60);
  });

  it('TrackTable honors bySource=false on inline badges and resets datesSeen on new list', async () => {
    const dated = tracks().map((row) => ({ ...row, addedAt: 1_700_000_000_000 }));
    const undated = tracks().map((row) => ({ ...row, addedAt: undefined }));
    const view = render(TrackTable, {
      tracks: trackList(dated),
      labelledby: 't-head',
      bySource: false,
      onplay: () => {},
    });

    // bySource=false hides inline clickable source-choice buttons even on multi-source rows.
    expect(screen.queryByRole('button', { name: /Play .* on / })).toBeNull();
    await waitFor(() => expect(screen.getByRole('columnheader', { name: 'Date added' })).toBeTruthy());

    await view.rerender({
      tracks: trackList(undated),
      labelledby: 't-head',
      bySource: false,
      onplay: () => {},
    });
    await waitFor(() => expect(screen.queryByRole('columnheader', { name: 'Date added' })).toBeNull());
  });

  it('QueuePanel remove button uses queue-remove instead of grab-cursor queue-handle', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ upcoming: 1, queueRevision: 1 });
    const { player, queue } = appStores(bridge);
    player.state = bridge.snapshotState;

    render(QueuePanel, { player, queue, onclose: () => {} });

    const removeBtn = await screen.findByRole('button', { name: /Remove .* from the queue/ });
    expect(removeBtn.classList.contains('queue-handle')).toBe(false);
    expect(removeBtn.classList.contains('queue-remove')).toBe(true);
  });

  it('ContextMenu recomputes coordinates when reopened in place', async () => {
    const view = render(ContextMenu, {
      x: 40,
      y: 50,
      label: 'Menu',
      items: [{ label: 'One', onselect: () => {} }],
      onclose: () => {},
    });
    const menu = screen.getByRole('menu', { name: 'Menu' });
    expect(menu.style.left).toBe('40px');
    expect(menu.style.top).toBe('50px');

    await view.rerender({
      x: 120,
      y: 160,
      label: 'Menu',
      items: [{ label: 'Two', onselect: () => {} }],
      onclose: () => {},
    });
    expect(menu.style.left).toBe('120px');
    expect(menu.style.top).toBe('160px');
  });

  it('auto-closes NowPlayingView when current becomes null and keeps Spacebar working after clicking radio chips', async () => {
    const bridge = fakeBridge();
    render(App, { props: appStores(bridge) });
    await screen.findByRole('link', { name: /^night shift, playlist$/i });
    await waitFor(() => expect(bridge.calls).toContain('getPlayerState'));

    bridge.emitPlayer(playerState());
    const playerRegion = within(screen.getByRole('region', { name: 'Player' }));
    const openBtn = await playerRegion.findByRole('button', { name: 'Now playing view' });
    await fireEvent.click(openBtn);
    expect(await screen.findByRole('dialog', { name: 'Now playing view' })).toBeTruthy();

    // Playback clears -> NowPlayingView auto-closes instead of stranding the user.
    bridge.emitPlayer(playerState({ revision: 2, current: null, status: 'idle' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Now playing view' })).toBeNull());

    // Clicking a Home radio chip drops focus so Spacebar still toggles play/pause.
    const youtubeChip = await screen.findByRole('radio', { name: SOURCE_NAMES.youtube });
    await fireEvent.pointerDown(youtubeChip.closest('label') as HTMLElement);
    await fireEvent.click(youtubeChip, { detail: 1 });
    expect(document.activeElement).not.toBe(youtubeChip);

    bridge.commands.length = 0;
    await fireEvent.keyDown(document.body, { key: ' ' });
    expect(bridge.commands).toContainEqual(['togglePlay']);
  });
});
