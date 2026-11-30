// The script Rust puts in Spotify's web player, run against a stand-in of the
// signed-in page.
import { beforeAll, describe, expect, it } from 'vitest';
import script from '../src-tauri/src/sources/spotify/web_player/player.js?raw';

const ID = '4uLU6hMCjMI75M1A2tKUQC';
const ALBUM = '/album/1AbbAD01UOkL5KQINxEfv4';

interface Player {
  state(volume: number): { track_id: string | null; music_link: boolean; title: string | null };
}

const player = () => (window as unknown as { __lumenPlayer: Player }).__lumenPlayer;

/**
 * The signed-in now-playing widget as the real page shows it: its title links to
 * the album, and nothing in it links to the track.
 */
function widget(titleHref = ALBUM): Element {
  document.body.innerHTML = `
    <div data-testid="now-playing-bar">
      <div data-testid="now-playing-widget-v2">
        <a data-testid="context-item-link" href="${titleHref}">Song</a>
        <a href="/artist/2eBqkaIfoNsOPCQCQEy5fD">Band</a>
      </div>
    </div>`;
  return document.querySelector('[data-testid="context-item-link"]') as Element;
}

/**
 * What React keeps on the elements it rendered: each fiber's props and its
 * parent. Above the link are the components of the real page's title, of which
 * only the outer one holds the song's address, and then the widget itself.
 */
function rendered(link: Element, title: object, above: object = {}) {
  const outside = { memoizedProps: above, return: null };
  const root = { memoizedProps: {}, stateNode: link.parentElement, return: outside };
  const owner = { memoizedProps: title, return: root };
  const marquee = { memoizedProps: { title: 'Song' }, return: owner };
  const router = { memoizedProps: { to: ALBUM }, return: marquee };
  Object.assign(link, { __reactFiber$k3j9: { memoizedProps: {}, return: router } });
}

describe("the web player's page script", () => {
  beforeAll(() => {
    new Function(script)();
  });

  it('names the song behind a title that links to the album', () => {
    rendered(widget(), { uri: `spotify:track:${ID}`, marquee: true });

    expect(player().state(1)).toMatchObject({ track_id: ID, music_link: true, title: 'Song' });
  });

  it.each([
    ['no address', {}],
    ['an episode', { uri: `spotify:episode:${ID}` }],
    ['an ad', { uri: `spotify:ad:${ID}` }],
    ['a malformed id', { uri: 'spotify:track:short' }],
    ['an address that is no text', { uri: 7 }],
  ])('names no song for %s', (_, title) => {
    rendered(widget(), title);

    expect(player().state(1).track_id).toBeNull();
  });

  it('takes no address from outside the widget', () => {
    rendered(widget(), {}, { uri: `spotify:track:${ID}` });

    expect(player().state(1).track_id).toBeNull();
  });

  it('names no song for an element React keeps nothing on', () => {
    widget();

    expect(player().state(1).track_id).toBeNull();
  });

  it('takes the id from a track link where there is one', () => {
    widget(`/track/${ID}`);

    expect(player().state(1).track_id).toBe(ID);
  });
});
