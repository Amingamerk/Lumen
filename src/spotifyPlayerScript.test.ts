// The script Rust puts in Spotify's web player, run against a stand-in of the
// signed-in page.
import { beforeAll, describe, expect, it } from 'vitest';
import script from '../src-tauri/src/sources/spotify/web_player/player.js?raw';

const ID = '4uLU6hMCjMI75M1A2tKUQC';
const OTHER = '7ouMYWpwJ422jRcDASZB7P';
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

interface Fiber {
  memoizedProps: object;
  stateNode?: unknown;
  return: Fiber | null;
  child?: Fiber;
  sibling?: Fiber;
  alternate?: Fiber;
}

/** A fiber with these children, which point back to it. */
function fiber(memoizedProps: object, children: Fiber[] = [], stateNode?: unknown): Fiber {
  const made: Fiber = { memoizedProps, stateNode, return: null, child: children[0] };
  children.forEach((child, index) => {
    child.return = made;
    child.sibling = children[index + 1];
  });
  return made;
}

/**
 * One tree as React keeps it, from its host root down to the title link. Above
 * the link are the components of the real page's title, of which only the outer
 * one holds the song's address, and then the widget itself.
 */
function tree(link: Element, title: object, root: { current?: Fiber }, above: object = {}) {
  const anchor = fiber({}, [], link);
  const router = fiber({ to: ALBUM }, [anchor]);
  const marquee = fiber({ title: 'Song' }, [router]);
  const owner = fiber(title, [marquee]);
  const widgetFiber = fiber({}, [fiber({}), owner], link.parentElement);
  const outside = fiber(above, [widgetFiber]);
  const host = fiber({}, [outside], root);
  return { host, outside, widgetFiber, owner, marquee, router, anchor };
}

type Tree = ReturnType<typeof tree>;

/** Makes each fiber of one tree the other's alternate, as an update does. */
function paired(before: Tree, after: Tree) {
  for (const name of Object.keys(before) as (keyof Tree)[]) {
    before[name].alternate = after[name];
    after[name].alternate = before[name];
  }
}

/** What React keeps on an element: the fiber it was first drawn with. */
function keep(link: Element, kept: Fiber) {
  Object.assign(link, { __reactFiber$k3j9: kept });
}

/** The link as React has drawn it once. */
function rendered(link: Element, title: object, above: object = {}) {
  const root: { current?: Fiber } = {};
  const drawn = tree(link, title, root, above);
  root.current = drawn.host;
  keep(link, drawn.anchor);
}

/** The link after an update from one song to another, and which tree is shown. */
function updated(link: Element, shown: 'first' | 'second') {
  const root: { current?: Fiber } = {};
  const first = tree(link, { uri: `spotify:track:${ID}` }, root);
  const second = tree(link, { uri: `spotify:track:${OTHER}` }, root);
  paired(first, second);
  root.current = shown === 'first' ? first.host : second.host;
  keep(link, first.anchor);
  return { root, first, second };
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

  it('names the song shown now, not the one the link was first drawn with', () => {
    updated(widget(), 'second');

    expect(player().state(1).track_id).toBe(OTHER);
  });

  it('keeps to the first tree while that is the one shown', () => {
    updated(widget(), 'first');

    expect(player().state(1).track_id).toBe(ID);
  });

  it('is not misled by a part left as it was that points to its old parent', () => {
    const { second, first } = updated(widget(), 'second');
    // Below the title nothing changed: the new parent has the old child, which
    // still names the old parent.
    second.owner.child = first.marquee;

    expect(player().state(1).track_id).toBe(OTHER);
  });

  it('names no song when it cannot tell which tree is shown', () => {
    const { root } = updated(widget(), 'second');
    root.current = fiber({});

    expect(player().state(1).track_id).toBeNull();
  });

  it('names no song for a link that is no longer in what is shown', () => {
    const { second } = updated(widget(), 'second');
    second.widgetFiber.child = undefined;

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

  it('locks media element volume to lumen level against page writes', () => {
    player().state(0.512);
    const audio = new Audio();

    expect(audio.volume).toBeCloseTo(0.512, 5);
    audio.volume = 0.2;
    expect(audio.volume).toBeCloseTo(0.512, 5);

    player().state(0.125);
    expect(audio.volume).toBeCloseTo(0.125, 5);
  });

  it('raises spotify volume slider to max when lumen volume is positive', () => {
    document.body.innerHTML = `
      <div data-testid="now-playing-bar">
        <div data-testid="volume-bar">
          <input type="range" min="0" max="1" step="0.01" value="0.4" />
        </div>
      </div>`;
    const input = document.querySelector('[data-testid="volume-bar"] input') as HTMLInputElement;
    let inputs = 0;
    let changes = 0;
    input.addEventListener('input', () => (inputs += 1));
    input.addEventListener('change', () => (changes += 1));

    player().state(0);
    expect(input.value).toBe('0.4');
    expect([inputs, changes]).toEqual([0, 0]);

    player().state(0.512);
    expect(input.value).toBe('1');
    expect([inputs, changes]).toEqual([1, 1]);

    player().state(0.25);
    expect(input.value).toBe('1');
    expect([inputs, changes]).toEqual([1, 1]);
  });
});
