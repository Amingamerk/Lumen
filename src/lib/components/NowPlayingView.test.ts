import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { appStores, deferred, fakeBridge, playerState, queueSlice, tracks } from '../testing';
import type { PlaybackStatus, TrackLyrics, TrackRow } from '../ipc';
import NowPlayingView from './NowPlayingView.svelte';

function open(onclose = () => {}, extra: Record<string, unknown> = {}) {
  const bridge = fakeBridge();
  bridge.snapshotState = playerState();
  const { player, queue, library } = appStores(bridge);
  player.state = bridge.snapshotState;
  const view = render(NowPlayingView, { props: { player, queue, library, onclose, ...extra } });
  return { bridge, player, queue, library, view };
}

const more = (n: number): TrackRow => ({ ...tracks()[0], id: `r${n}`, title: `Related ${n}` });
const related = (): TrackRow[] => [tracks()[1], more(1), more(2)];
const asked = (bridge: { commands: unknown[][] }) =>
  bridge.commands.filter(([name]) => name === 'getRelatedTracks');

describe('NowPlayingView', () => {
  it('renders the view with Up next and Related tabs, and closes', async () => {
    const onclose = vi.fn();
    open(onclose);

    const dialog = screen.getByRole('dialog', { name: 'Now playing view' });
    expect(dialog.getAttribute('aria-modal')).toBeNull();
    expect(screen.getByRole('tab', { name: 'Up next' })).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Related' })).toBeTruthy();
    expect(screen.getByText('Harbor Lights')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Close now playing view' }));
    expect(onclose).toHaveBeenCalledOnce();

    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(onclose).toHaveBeenCalledTimes(2);
  });

  it('lets the backdrop drift only while a song plays or is on its way', async () => {
    const { player } = open();
    const still = () =>
      screen.getByTestId('now-playing-backdrop').classList.contains('paused');
    const become = async (status: PlaybackStatus) => {
      player.state = playerState({ status });
      await tick();
    };

    // Loading and reconnecting keep it going, so it does not stop between two songs.
    for (const status of ['playing', 'loading', 'reconnecting'] as const) {
      await become(status);
      expect(still(), status).toBe(false);
    }
    for (const status of ['paused', 'idle', 'ended', 'error'] as const) {
      await become(status);
      expect(still(), status).toBe(true);
    }

    player.state = null;
    await tick();
    expect(still()).toBe(true);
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
    expect(await screen.findByText('No related tracks')).toBeTruthy();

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

  it('plays or pauses from the cover, and keeps Like and radio out of the stage', async () => {
    const { bridge, player } = open();

    const cover = screen.getByRole('button', { name: /^(Play|Pause) Harbor Lights$/ });
    await fireEvent.click(cover);

    await waitFor(() => expect(bridge.commands.some(([name]) => name === 'togglePlay')).toBe(true));
    expect(player.state?.current).toBeTruthy();
    const feature = document.querySelector('.now-playing-feature') as HTMLElement;
    expect(feature.querySelectorAll('button')).toHaveLength(1);
  });

  it('shows synced lyrics, highlights the active line, and seeks on click', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ positionMs: 12_000 });
    const id = bridge.snapshotState.current?.track.id ?? '';
    bridge.lyricsByTrack[id] = {
      trackId: id,
      status: 'synced',
      synced: [
        { timeMs: 0, text: 'First lyric line' },
        { timeMs: 10_000, text: 'Second lyric line' },
        { timeMs: 25_000, text: 'Third lyric line' },
      ],
      plain: 'First lyric line\nSecond lyric line\nThird lyric line',
      source: 'LRCLIB',
    };
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    player.positionMs = 12_000;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });

    await fireEvent.click(screen.getByRole('tab', { name: 'Lyrics' }));

    const second = await screen.findByRole('button', { name: 'Second lyric line' });
    expect(second.getAttribute('aria-current')).toBe('true');

    player.positionMs = 26_000;
    const third = screen.getByRole('button', { name: 'Third lyric line' });
    await waitFor(() => expect(third.getAttribute('aria-current')).toBe('true'));

    await fireEvent.click(screen.getByRole('button', { name: 'First lyric line' }));
    expect(bridge.commands).toContainEqual(['seek', 0]);
  });

  it.each([
    [
      'plain',
      { status: 'plain' as const, synced: [], plain: 'Plain verse\nSecond line', source: 'LRCLIB' },
      'Plain verse',
    ],
    [
      'instrumental',
      { status: 'instrumental' as const, synced: [], plain: null, source: 'LRCLIB' },
      'Instrumental track',
    ],
  ])('renders %s lyrics fallback cleanly', async (_label, payload, expectedText) => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState();
    const id = bridge.snapshotState.current?.track.id ?? '';
    bridge.lyricsByTrack[id] = { trackId: id, ...payload };
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });

    await fireEvent.click(screen.getByRole('tab', { name: 'Lyrics' }));

    expect(await screen.findByText(new RegExp(expectedText))).toBeTruthy();
  });
});

describe('NowPlayingView Related tab', () => {
  it('asks for related songs only while the tab is open', async () => {
    const { bridge, player } = open();
    bridge.relatedByTrack.t1 = related();
    await screen.findByText('Harbor Lights');
    expect(asked(bridge)).toHaveLength(0);

    await fireEvent.click(screen.getByRole('tab', { name: 'Lyrics' }));
    expect(asked(bridge)).toHaveLength(0);

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    expect(await screen.findByRole('button', { name: 'Play Lamplighter' })).toBeTruthy();
    expect(asked(bridge)).toEqual([['getRelatedTracks', 't1']]);

    // Up next stays the queue, and a skip with the tab closed asks nothing.
    await fireEvent.click(screen.getByRole('tab', { name: 'Up next' }));
    player.state = playerState({
      current: { key: 2, track: tracks()[1], autoplay: false, alone: false },
    });
    await screen.findByText(queueSlice(0, 1, 3).items[0].track.title);
    expect(asked(bridge)).toHaveLength(1);
    expect(bridge.commands.some(([name]) => name === 'startRadio')).toBe(false);
    expect(bridge.commands.some(([name]) => name === 'queueTrack')).toBe(false);
  });

  it('shows a loading state, then the songs', async () => {
    const { bridge } = open();
    const answer = deferred<TrackRow[]>();
    bridge.answerRelated = () => answer.promise;

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    expect(screen.getByRole('status').textContent).toContain('Finding related tracks');

    answer.resolve(related());
    expect(await screen.findByRole('button', { name: 'Play Lamplighter' })).toBeTruthy();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('keeps the rows and an open menu when the same song is paused', async () => {
    const { bridge, player } = open();
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    const row = await screen.findByRole('button', { name: 'Play Lamplighter' });
    await fireEvent.contextMenu(row);
    await screen.findByRole('menu');

    player.state = playerState({ status: 'paused', volume: 0.2 });
    await tick();

    expect(asked(bridge)).toEqual([['getRelatedTracks', 't1']]);
    expect(screen.getByRole('button', { name: 'Play Lamplighter' })).toBeTruthy();
    expect(screen.getByRole('menu')).toBeTruthy();
  });

  it('closes an open menu when the song changes', async () => {
    const { bridge, player } = open();
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    await fireEvent.contextMenu(await screen.findByRole('button', { name: 'Play Lamplighter' }));
    await screen.findByRole('menu');

    player.state = playerState({
      current: { key: 2, track: tracks()[1], autoplay: false, alone: false },
    });

    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  });

  it('drops an answer for a song that has gone', async () => {
    const { bridge, player } = open();
    const first = deferred<TrackRow[]>();
    const answers: Record<string, Promise<TrackRow[]> | TrackRow[]> = {
      t1: first.promise,
      t2: [more(9)],
    };
    bridge.answerRelated = (id) => answers[id];
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));

    player.state = playerState({
      current: { key: 2, track: tracks()[1], autoplay: false, alone: false },
    });
    const second = more(9);
    expect(await screen.findByRole('button', { name: `Play ${second.title}` })).toBeTruthy();
    first.resolve(related());
    await Promise.resolve();
    await Promise.resolve();

    expect(screen.queryByRole('button', { name: 'Play Lamplighter' })).toBeNull();
    expect(screen.getByRole('button', { name: `Play ${second.title}` })).toBeTruthy();
  });

  it('drops an answer that arrives after the tab was left', async () => {
    const { bridge } = open();
    const answer = deferred<TrackRow[]>();
    bridge.answerRelated = () => answer.promise;
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    await fireEvent.click(screen.getByRole('tab', { name: 'Up next' }));

    answer.resolve(related());
    await Promise.resolve();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));

    expect(screen.queryByRole('button', { name: 'Play Lamplighter' })).toBeNull();
  });

  it('says what went wrong, and tries again', async () => {
    const { bridge } = open();
    let tries = 0;
    bridge.answerRelated = async () => {
      tries += 1;
      if (tries === 1) throw new Error('offline');
      return related();
    };

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    expect(await screen.findByText('Could not load related tracks')).toBeTruthy();
    expect(screen.getByText('offline')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));

    expect(await screen.findByRole('button', { name: 'Play Lamplighter' })).toBeTruthy();
  });

  it('plays a row from the related songs, leaving the queue to the list', async () => {
    const { bridge } = open();
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));

    await fireEvent.click(await screen.findByRole('button', { name: 'Play Lamplighter' }));

    expect(bridge.commands).toContainEqual([
      'playList',
      { kind: 'row', ids: related().map((row) => row.id) },
      0,
      related()[0].id,
    ]);
  });

  it('queues a row next or last from its own buttons, and likes it', async () => {
    const onqueue = vi.fn();
    const { bridge } = open(() => {}, { onqueue });
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    const [row] = related();

    await fireEvent.click(await screen.findByRole('button', { name: `Play ${row.title} next` }));
    await fireEvent.click(screen.getByRole('button', { name: `Add ${row.title} to the queue` }));
    await fireEvent.click(screen.getByRole('button', { name: `Like ${row.title}` }));

    expect(onqueue).toHaveBeenNthCalledWith(1, row.id, 'next', row.title);
    expect(onqueue).toHaveBeenNthCalledWith(2, row.id, 'last', row.title);
    await waitFor(() => expect(bridge.likedIds).toContain(row.id));
  });

  // No radio is provided here, so its item is left out.
  it('opens the full track menu on a row', async () => {
    const onqueue = vi.fn();
    const onadd = vi.fn();
    const { bridge } = open(() => {}, { onqueue, onadd });
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    const [row] = related();
    const play = await screen.findByRole('button', { name: `Play ${row.title}` });

    await fireEvent.contextMenu(play);

    const menu = await screen.findByRole('menu');
    const labels = Array.from(menu.querySelectorAll('[role="menuitem"]')).map((item) =>
      item.textContent?.trim(),
    );
    expect(labels).toEqual([
      'Play next',
      'Add to queue',
      'Add to playlist',
      'Like',
    ]);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Add to playlist' }));
    expect(onadd).toHaveBeenCalledWith(row);
  });

  it('watches related rows so already-liked songs show as liked and unlike on click', async () => {
    const { bridge } = open();
    const [row] = related();
    bridge.likedIds = [row.id];
    bridge.relatedByTrack.t1 = related();

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));

    const likeBtn = await screen.findByRole('button', { name: `Like ${row.title}` });
    await waitFor(() => expect(likeBtn.getAttribute('aria-pressed')).toBe('true'));
    await fireEvent.click(likeBtn);
    await waitFor(() => expect(bridge.likedIds).not.toContain(row.id));
  });

  it('dismisses the related context menu on Escape without closing the view', async () => {
    const onclose = vi.fn();
    const { bridge } = open(onclose);
    bridge.relatedByTrack.t1 = related();
    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    const [row] = related();
    const play = await screen.findByRole('button', { name: `Play ${row.title}` });

    await fireEvent.contextMenu(play);
    const menu = await screen.findByRole('menu');
    const firstItem = menu.querySelector('[role="menuitem"]') as HTMLElement;
    await fireEvent.keyDown(firstItem, { key: 'Escape' });

    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(onclose).not.toHaveBeenCalled();
  });
});

describe('NowPlayingView up next and lyrics (#483)', () => {
  it('shows how many more songs wait past the row cap', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState();
    bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, 80);
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });

    expect(await screen.findByText('+30 more in queue')).toBeTruthy();
  });

  it('asks for the Up next window only while that tab is open', async () => {
    const { bridge, player } = open();
    await waitFor(() => expect(bridge.queueRequests.length).toBeGreaterThan(0));

    await fireEvent.click(screen.getByRole('tab', { name: 'Related' }));
    const before = bridge.queueRequests.length;
    player.state = playerState({ queueRevision: 7 });
    await Promise.resolve();
    expect(bridge.queueRequests).toHaveLength(before);

    await fireEvent.click(screen.getByRole('tab', { name: 'Up next' }));
    await waitFor(() => expect(bridge.queueRequests.length).toBeGreaterThan(before));
  });

  it('pauses lyrics following on manual scroll and resumes from the jump pill', async () => {
    const bridge = fakeBridge();
    bridge.snapshotState = playerState({ positionMs: 12_000 });
    const id = bridge.snapshotState.current?.track.id ?? '';
    bridge.lyricsByTrack[id] = {
      trackId: id,
      status: 'synced',
      synced: [
        { timeMs: 0, text: 'First lyric line' },
        { timeMs: 10_000, text: 'Second lyric line' },
        { timeMs: 25_000, text: 'Third lyric line' },
      ],
      plain: null,
      source: 'LRCLIB',
    };
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    player.positionMs = 12_000;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;

    await fireEvent.click(screen.getByRole('tab', { name: 'Lyrics' }));
    const second = await screen.findByRole('button', { name: 'Second lyric line' });
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: 'Jump to current line' })).toBeNull();

    await fireEvent.wheel(second);
    const jump = await screen.findByRole('button', { name: 'Jump to current line' });
    scrollIntoView.mockClear();
    player.positionMs = 26_000;
    await Promise.resolve();
    await Promise.resolve();
    expect(scrollIntoView).not.toHaveBeenCalled();

    await fireEvent.click(jump);
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: 'Jump to current line' })).toBeNull();

    await fireEvent.touchMove(second);
    expect(await screen.findByRole('button', { name: 'Jump to current line' })).toBeTruthy();
  });
});

describe('NowPlayingView Lyrics tab availability', () => {
  function openWith(payload: Partial<TrackLyrics> | Error | null, bridge = fakeBridge()) {
    bridge.snapshotState = playerState();
    const id = bridge.snapshotState.current?.track.id ?? '';
    if (payload instanceof Error) {
      bridge.answerLyrics = () => Promise.reject(payload);
    } else if (payload) {
      bridge.lyricsByTrack[id] = { trackId: id, status: 'synced', synced: [], plain: null, source: null, ...payload };
    }
    const { player, queue, library } = appStores(bridge);
    player.state = bridge.snapshotState;
    render(NowPlayingView, { props: { player, queue, library, onclose: () => {} } });
    return { bridge, player, id };
  }
  const lyricsTab = () => screen.getByRole<HTMLButtonElement>('tab', { name: 'Lyrics' });
  const fetched = (bridge: { calls: string[] }) => bridge.calls.filter((c) => c === 'getLyrics');

  it('disables the tab with a tooltip when no lyrics were found', async () => {
    openWith({ status: 'notFound' });

    await waitFor(() => expect(lyricsTab().disabled).toBe(true));
    expect(lyricsTab().getAttribute('title')).toBe('No lyrics available');
  });

  it('disables the tab when asking for lyrics failed', async () => {
    openWith(new Error('offline'));

    await waitFor(() => expect(lyricsTab().disabled).toBe(true));
  });

  it('keeps the tab for instrumental songs and asks for the lyrics once', async () => {
    const { bridge } = openWith({ status: 'instrumental' });
    await waitFor(() => expect(fetched(bridge)).toHaveLength(1));

    expect(lyricsTab().disabled).toBe(false);
    await fireEvent.click(lyricsTab());
    expect(await screen.findByText('Instrumental track')).toBeTruthy();
    expect(fetched(bridge)).toHaveLength(1);
  });

  it('skips the disabled tab with the arrow keys', async () => {
    openWith({ status: 'notFound' });
    await waitFor(() => expect(lyricsTab().disabled).toBe(true));
    const related = screen.getByRole('tab', { name: 'Related' });

    await fireEvent.keyDown(related, { key: 'ArrowRight' });

    expect(screen.getByRole('tab', { name: 'Up next' }).getAttribute('aria-selected')).toBe('true');
  });

  it('goes back to Up next when the song changes to one without lyrics', async () => {
    const { bridge, player, id } = openWith({ status: 'plain', plain: 'Some words', source: 'LRCLIB' });
    await waitFor(() => expect(lyricsTab().disabled).toBe(false));
    await fireEvent.click(lyricsTab());
    expect(await screen.findByText('Some words')).toBeTruthy();
    expect(id).toBe('t1');

    player.state = playerState({
      current: { key: 2, track: tracks()[1], autoplay: false, alone: false },
    });

    await waitFor(() =>
      expect(screen.getByRole('tab', { name: 'Up next' }).getAttribute('aria-selected')).toBe('true'),
    );
    expect(lyricsTab().disabled).toBe(true);
    expect(fetched(bridge)).toHaveLength(2);
  });

  it('sits in the stage: the cover and the docked tabs, with no dialog backdrop', () => {
    openWith({ status: 'notFound' });

    const view = screen.getByRole('dialog', { name: 'Now playing view' });
    expect(view.querySelector('.now-playing-feature .now-playing-cover')).toBeTruthy();
    expect(view.querySelector('.now-playing-dock [role="tablist"]')).toBeTruthy();
  });
  it('asks for the big 800px cover and paints an ambient backdrop from the 64px thumbnail', async () => {
    open();

    const view = screen.getByRole('dialog', { name: 'Now playing view' });
    const id = encodeURIComponent(tracks()[0].id);
    await waitFor(() =>
      expect(view.querySelector(`.now-playing-cover img[src$="/art/800/${id}"]`)).toBeTruthy(),
    );
    const backdrop = screen.getByTestId('now-playing-backdrop');
    expect(backdrop.getAttribute('aria-hidden')).toBe('true');
    expect(backdrop.querySelector(`img[src$="/art/64/${id}"]`)).toBeTruthy();
  });

  it('has no backdrop picture for a song without art', async () => {
    const { player } = open();
    player.state = playerState({
      current: { key: 2, track: tracks()[1], autoplay: false, alone: false },
    });

    await waitFor(() =>
      expect(screen.getByTestId('now-playing-backdrop').querySelector('img')).toBeNull(),
    );
  });

  it('toggles fullscreen with the button and F11, which the webview does not get', async () => {
    const ontogglefullscreen = vi.fn();
    open(() => {}, { ontogglefullscreen });

    await fireEvent.click(screen.getByRole('button', { name: 'Enter fullscreen' }));
    expect(ontogglefullscreen).toHaveBeenCalledTimes(1);

    const pressed = fireEvent.keyDown(document.body, { key: 'F11' });
    expect(await pressed).toBe(false);
    expect(ontogglefullscreen).toHaveBeenCalledTimes(2);
  });

  it('leaves F11 alone and shows no button without a toggle', async () => {
    open();

    expect(screen.queryByRole('button', { name: /fullscreen/i })).toBeNull();
    expect(await fireEvent.keyDown(document.body, { key: 'F11' })).toBe(true);
  });

  it('exits fullscreen on Escape before it closes, and labels the button to match', async () => {
    const onclose = vi.fn();
    const ontogglefullscreen = vi.fn();
    open(onclose, { fullscreen: true, ontogglefullscreen });

    expect(screen.getByRole('button', { name: 'Exit fullscreen' })).toBeTruthy();
    expect(screen.getByRole('dialog', { name: 'Now playing view' }).hasAttribute('data-fullscreen')).toBe(
      true,
    );

    await fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(ontogglefullscreen).toHaveBeenCalledOnce();
    expect(onclose).not.toHaveBeenCalled();
  });
  it('survives a quick switch from one song to another and back', async () => {
    const { player } = open();
    const [a, b] = tracks();
    const play = (track: TrackRow) =>
      (player.state = playerState({ current: { key: 3, track, autoplay: false, alone: false } }));
    const withArt = { ...b, hasArt: true };

    play(withArt);
    await waitFor(() =>
      expect(screen.getByTestId('now-playing-backdrop').querySelectorAll('img').length).toBe(2),
    );
    play(a);
    await waitFor(() => {
      const srcs = [...screen.getByTestId('now-playing-backdrop').querySelectorAll('img')].map((img) =>
        img.getAttribute('src'),
      );
      expect(srcs.at(-1)).toContain(encodeURIComponent(a.id));
      expect(new Set(srcs).size).toBe(srcs.length);
    });
  });

  it('hides and restores the right-hand dock while keeping fullscreen and close controls', async () => {
    const onclose = vi.fn();
    const ontogglefullscreen = vi.fn();
    open(onclose, { fullscreen: true, ontogglefullscreen });

    const dialog = screen.getByRole('dialog', { name: 'Now playing view' });
    expect(dialog.hasAttribute('data-dock-hidden')).toBe(false);
    expect(screen.getByRole('tab', { name: 'Up next' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Hide up next panel' }));
    expect(dialog.hasAttribute('data-dock-hidden')).toBe(true);
    expect(screen.queryByRole('tab', { name: 'Up next' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Exit fullscreen' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Close now playing view' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Show up next panel' }));
    expect(dialog.hasAttribute('data-dock-hidden')).toBe(false);
    expect(screen.getByRole('tab', { name: 'Up next' })).toBeTruthy();
  });

  it('shows inline cinema playback controls in fullscreen and wires them to the player', async () => {
    const { bridge } = open(() => {}, { fullscreen: true });

    expect(screen.getByRole('slider', { name: 'Seek' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Shuffle' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Repeat' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Shuffle' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Repeat' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Pause' }));

    expect(bridge.commands).toContainEqual(['toggleShuffle']);
    expect(bridge.commands).toContainEqual(['cycleRepeat']);
    expect(bridge.commands).toContainEqual(['togglePlay']);
  });
});
