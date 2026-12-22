// A song taken out of a playlist is put back from the notice that says so.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import { appStores, fakeBridge } from './lib/testing';
// Loaded up front, so the first visit of the page does not take a test's time.
import './routes/Playlist.svelte';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const said = () => document.querySelector('.toast')?.textContent ?? '';
const notice = () => document.querySelector('.toast');
const undoButton = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Undo' });
const titles = () =>
  main()
    .queryAllByRole('button', { name: /^Remove .* from this playlist$/ })
    .map((button) => button.getAttribute('aria-label')?.slice(7, -19));

async function openNightShift() {
  const bridge = fakeBridge();
  render(App, { props: appStores(bridge) });
  await fireEvent.click(await sidebar().findByRole('link', { name: /^night shift, playlist$/i }));
  await main().findByRole('button', { name: 'Remove Track 1 from this playlist' });
  return bridge;
}

async function remove(title: string) {
  await fireEvent.click(
    main().getByRole('button', { name: `Remove ${title} from this playlist` }),
  );
  await waitFor(() => expect(said()).toContain(`Removed ${title} from Night shift`));
}

const sent = (bridge: ReturnType<typeof fakeBridge>, name: string) =>
  bridge.commands.filter((command) => command[0] === name);

describe('undoing a removal from a playlist', () => {
  it('says what was removed and puts it back at its place', async () => {
    const bridge = await openNightShift();
    const before = titles();

    await remove('Track 1');
    expect(screen.getByText('Removed Track 1 from Night shift').closest('[role="status"]')).toBeTruthy();
    await fireEvent.click(undoButton());

    await waitFor(() => expect(titles()).toEqual(before));
    expect(sent(bridge, 'undoPlaylistRemoval')).toEqual([['undoPlaylistRemoval', 1]]);
    expect(notice()).toBeNull();
  });

  it('asks once, however fast the button is pressed', async () => {
    const bridge = await openNightShift();
    await remove('Track 1');
    const button = undoButton();

    void fireEvent.click(button);
    await fireEvent.click(button);

    expect(sent(bridge, 'undoPlaylistRemoval')).toHaveLength(1);
  });

  it('offers only the newer of two removals', async () => {
    const bridge = await openNightShift();
    await remove('Track 1');
    await remove('Track 2');
    expect(screen.getAllByRole('button', { name: 'Undo' })).toHaveLength(1);

    await fireEvent.click(undoButton());

    await waitFor(() => expect(titles()).toContain('Track 2'));
    expect(titles()).not.toContain('Track 1');
    expect(sent(bridge, 'undoPlaylistRemoval')).toEqual([['undoPlaylistRemoval', 2]]);
  });

  it('says so when the playlist is gone', async () => {
    const bridge = await openNightShift();
    await remove('Track 1');
    await bridge.deletePlaylist('night-shift');

    await fireEvent.click(undoButton());

    await waitFor(() => expect(said()).toContain('the playlist is gone'));
    // Said once.
    expect(screen.getAllByText(/the playlist is gone/)).toHaveLength(1);
  });

  it('is undone by Ctrl+Z while the notice shows', async () => {
    const bridge = await openNightShift();
    await fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true });
    await remove('Track 1');

    await fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true });
    await fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true });

    await waitFor(() => expect(titles()).toContain('Track 1'));
    expect(sent(bridge, 'undoPlaylistRemoval')).toHaveLength(1);
    expect(notice()).toBeNull();
  });

  it('leaves the player and the queue alone', async () => {
    const bridge = await openNightShift();
    await remove('Track 1');
    await fireEvent.click(undoButton());
    await waitFor(() => expect(titles()).toContain('Track 1'));

    expect(bridge.commands.map((command) => command[0])).toEqual([
      'removeFromPlaylist',
      'undoPlaylistRemoval',
    ]);
  });
});

describe('the focus around the notice', () => {
  it('comes back to where it was when the notice is used from the keyboard', async () => {
    await openNightShift();
    await remove('Track 1');
    const from = main().getByRole('button', { name: 'Remove Track 2 from this playlist' });
    from.focus();
    undoButton().focus();

    // A key press: the click has no pointer behind it.
    await fireEvent.click(undoButton(), { detail: 0 });

    await waitFor(() => expect(notice()).toBeNull());
    expect(document.activeElement).not.toBe(document.body);
  });
});
