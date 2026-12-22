// An unlike and a cleared queue are undone from the notice that says so.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, deferred, fakeBridge, playerState, queueSlice, showSearch } from './lib/testing';

const main = () => within(screen.getByRole('main'));
const panel = () => within(screen.getByRole('complementary', { name: 'Queue' }));
const said = () => document.querySelector('.toast')?.textContent ?? '';
const notice = () => document.querySelector('.toast');
const undoButton = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Undo' });
const ctrlZ = () => fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true });
const heart = (title: string) => main().getByRole('button', { name: `Like ${title}` });
const liked = (title: string) => heart(title).getAttribute('aria-pressed') === 'true';

type Fake = ReturnType<typeof fakeBridge>;

const sent = (bridge: Fake, name: string) =>
  bridge.commands.filter((command) => command[0] === name);

async function openApp(bridge: Fake) {
  render(App, { props: appStores(bridge) });
  await screen.findByRole('link', { name: /^night shift, playlist$/i });
  await waitFor(() => expect(bridge.calls).toContain('getPlayerState'));
  return bridge;
}

/** Search results with both songs liked. */
async function openLiked(bridge = fakeBridge()) {
  bridge.accountStatus = 'connected';
  bridge.likedIds = ['t2', 't1'];
  await openApp(bridge);
  await showSearch();
  await screen.findByRole('region', { name: 'Songs' });
  await waitFor(() => expect(liked('Harbor Lights') && liked('Lamplighter')).toBe(true));
  return bridge;
}

async function unlike(title: string) {
  await fireEvent.click(heart(title));
  await waitFor(() => expect(said()).toContain(`Removed ${title} from Liked songs`));
}

describe('undoing an unlike', () => {
  it('says so and puts the like back where it was', async () => {
    const bridge = await openLiked();

    await unlike('Harbor Lights');
    await fireEvent.click(undoButton());

    await waitFor(() => expect(liked('Harbor Lights')).toBe(true));
    expect(bridge.likedIds).toEqual(['t2', 't1']);
    expect(bridge.commands).toEqual([['unlikeTrack', 't1'], ['undoUnlike', 1]]);
    expect(notice()).toBeNull();
  });

  it('is undone by Ctrl+Z, the newest of two only', async () => {
    const bridge = await openLiked();
    await unlike('Harbor Lights');
    await unlike('Lamplighter');
    expect(screen.getAllByRole('button', { name: 'Undo' })).toHaveLength(1);

    await ctrlZ();
    await ctrlZ();

    await waitFor(() => expect(liked('Lamplighter')).toBe(true));
    expect(liked('Harbor Lights')).toBe(false);
    expect(sent(bridge, 'undoUnlike')).toEqual([['undoUnlike', 2]]);
  });

  it('keeps the newest offer when an older answer comes late', async () => {
    const bridge = await openLiked();
    const late = deferred<null>();
    const unliking = bridge.unlikeTrack;
    let first = true;
    bridge.unlikeTrack = async (id: string) => {
      const answer = await unliking(id);
      if (first) {
        first = false;
        await late.promise;
      }
      return answer;
    };

    await fireEvent.click(heart('Harbor Lights'));
    await unlike('Lamplighter');
    late.resolve(null);
    await new Promise((done) => setTimeout(done));

    expect(said()).toContain('Lamplighter');
    await ctrlZ();
    expect(sent(bridge, 'undoUnlike')).toEqual([['undoUnlike', 2]]);
  });

  it('offers nothing after a like', async () => {
    const bridge = await openLiked();
    await unlike('Harbor Lights');
    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    await fireEvent.click(heart('Harbor Lights'));

    await waitFor(() => expect(liked('Harbor Lights')).toBe(true));
    expect(notice()).toBeNull();
    expect(sent(bridge, 'likeTrack')).toHaveLength(1);
  });
});

/** The app with the queue panel open on five upcoming entries. */
async function openQueue() {
  const bridge = fakeBridge();
  bridge.answerQueue = (offset, limit) => queueSlice(offset, limit, 5);
  await openApp(bridge);
  bridge.emitPlayer(playerState({ upcoming: 5 }));
  bridge.emit({ route: { view: 'home' }, queueOpen: true, canGoBack: false, canGoForward: false, entry: 0, revision: 1 });
  await screen.findByRole('complementary', { name: 'Queue' });
  await panel().findByRole('button', { name: 'Clear queue' });
  return bridge;
}

async function clear() {
  await fireEvent.click(panel().getByRole('button', { name: 'Clear queue' }));
  await waitFor(() => expect(said()).toContain('Cleared the queue'));
}

describe('undoing Clear queue', () => {
  it('says so and asks Rust to put it back', async () => {
    const bridge = await openQueue();

    await clear();
    await fireEvent.click(undoButton());

    await waitFor(() => expect(notice()).toBeNull());
    expect(bridge.commands).toEqual([['clearQueue'], ['undoClearQueue', 1]]);
  });

  it('is undone by Ctrl+Z', async () => {
    const bridge = await openQueue();
    await clear();

    await ctrlZ();
    await ctrlZ();

    expect(sent(bridge, 'undoClearQueue')).toEqual([['undoClearQueue', 1]]);
  });

  it('says so when the queue has moved on', async () => {
    const bridge = await openQueue();
    await clear();
    bridge.undoClearAnswer = false;

    await fireEvent.click(undoButton());

    await waitFor(() =>
      expect(said()).toContain('The queue has changed since, so it was not put back'),
    );
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('offers nothing when nothing was cleared', async () => {
    const bridge = await openQueue();
    bridge.clearedNumber = null;

    await fireEvent.click(panel().getByRole('button', { name: 'Clear queue' }));
    await new Promise((done) => setTimeout(done));

    expect(notice()).toBeNull();
  });
});
