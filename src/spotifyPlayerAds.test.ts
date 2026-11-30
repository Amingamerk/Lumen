// The script's own muting in Spotify's web player: an element is silent from the
// moment it plays until Rust says the song asked for is what plays, and falls
// silent again at once when an ad or another song shows. Run against a stand-in
// of the page with stand-in ads.
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import script from '../src-tauri/src/sources/spotify/web_player/player.js?raw';

const ID = '4uLU6hMCjMI75M1A2tKUQC';
const OTHER = '7ouMYWpwJ422jRcDASZB7P';

interface Player {
  state(volume: number): { media: { paused: boolean } | null };
  hear(id: string, title: string): void;
  skipAd(): string;
  leave(): void;
}

const player = () => (window as unknown as { __lumenPlayer: Player }).__lumenPlayer;

/** Whether each element was muted as the browser was asked to play it. */
const mutedAtPlay: boolean[] = [];
let skipped = 0;

const find = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement;

/** The bar with the song `id` under `title`. */
function show(id = ID, title = 'Song') {
  find('now-playing-widget').innerHTML =
    `<a href="/track/${id}"><span data-testid="context-item-info-title">${title}</span></a>`;
}

function advertElement() {
  const element = document.createElement('span');
  element.dataset.testid = 'context-item-info-ad-subtitle';
  find('now-playing-bar').append(element);
}

/** A media element the page plays, never put in the document, as the real one. */
function playing(element: HTMLAudioElement = new Audio()) {
  let paused = true;
  Object.defineProperty(element, 'paused', { configurable: true, get: () => paused });
  void element.play();
  paused = false;
  return element;
}

const fire = (element: Element, name: string) => element.dispatchEvent(new Event(name));
/** Lets the observer run. */
const settled = () => new Promise((done) => setTimeout(done));

/** A song that Rust has said may be heard. */
function heard() {
  show();
  const element = playing();
  player().hear(ID, 'Song');
  expect(element.muted).toBe(false);
  return element;
}

describe("the web player's own mute", () => {
  beforeAll(() => {
    HTMLMediaElement.prototype.play = function () {
      mutedAtPlay.push(this.muted);
      return Promise.resolve();
    };
    new Function(script)();
  });

  beforeEach(() => {
    document.title = 'Spotify';
    document.body.innerHTML = `
      <div data-testid="now-playing-bar">
        <div data-testid="now-playing-widget"></div>
        <button data-testid="control-button-skip-forward">next</button>
      </div>`;
    find('control-button-skip-forward').addEventListener('click', () => (skipped += 1));
    mutedAtPlay.length = 0;
    skipped = 0;
    vi.stubGlobal('navigator', { mediaSession: { metadata: null } });
  });

  it('mutes an element before it first plays', () => {
    show();

    const element = playing();

    expect(mutedAtPlay).toEqual([true]);
    expect(element.muted).toBe(true);
  });

  it('unmutes only when Rust says so', async () => {
    show();
    const element = playing();
    player().state(1);
    fire(element, 'playing');
    await settled();
    expect(element.muted).toBe(true);

    player().hear(ID, 'Song');

    expect(element.muted).toBe(false);
  });

  it('still reads an element it muted as the one that plays', () => {
    show();
    playing();

    expect(player().state(1).media).toMatchObject({ paused: false });
  });

  it.each([
    ['an ad element', advertElement],
    ['another song', () => show(OTHER, 'Song')],
    ['another title', () => show(ID, 'Another song')],
    ['an ad in the page title', () => (document.title = 'Advertisement')],
  ])('does not take the word while the page shows %s', (_, change) => {
    show();
    const element = playing();
    change();

    player().hear(ID, 'Song');

    expect(element.muted).toBe(true);
  });

  it.each([
    ['an ad element', advertElement],
    ['another song', () => show(OTHER, 'Song')],
    ['another title', () => show(ID, 'Another song')],
    ['an ad in the page title', () => (document.title = 'Advertisement')],
    ['an empty bar', () => (find('now-playing-widget').innerHTML = '')],
    [
      'a locked skip button',
      () => find('control-button-skip-forward').setAttribute('disabled', ''),
    ],
  ])('mutes as soon as the page shows %s, without a read', async (_, change) => {
    const element = heard();

    change();
    await settled();

    expect(element.muted).toBe(true);
  });

  it('stays muted after the song is back, until Rust says so again', async () => {
    const element = heard();
    show(OTHER);
    await settled();

    show();
    await settled();
    fire(element, 'playing');

    expect(element.muted).toBe(true);
    player().hear(ID, 'Song');
    expect(element.muted).toBe(false);
  });

  it.each(['playing', 'timeupdate'])('mutes on %s when only the media session says ad', (name) => {
    const element = heard();
    vi.stubGlobal('navigator', { mediaSession: { metadata: { title: 'Annonce' } } });

    fire(element, name);

    expect(element.muted).toBe(true);
  });

  it.each(['play', 'loadstart', 'emptied'])('mutes an element on %s', (name) => {
    const element = heard();

    fire(element, name);

    expect(element.muted).toBe(true);
  });

  it('mutes a second element before it plays, while the page still shows the song', () => {
    heard();
    mutedAtPlay.length = 0;

    const next = playing();

    expect(mutedAtPlay).toEqual([true]);
    expect(next.muted).toBe(true);
  });

  it('mutes an element the page starts again after a pause', () => {
    const element = heard();
    Object.defineProperty(element, 'paused', { configurable: true, get: () => true });
    mutedAtPlay.length = 0;

    void element.play();

    expect(mutedAtPlay).toEqual([true]);
  });

  it('mutes an element in the document that starts by itself', () => {
    show();
    const element = document.createElement('audio');
    document.body.append(element);

    fire(element, 'play');

    expect(element.muted).toBe(true);
  });

  it('takes back an unmute the page makes itself', () => {
    show();
    const element = playing();

    element.muted = false;
    fire(element, 'volumechange');

    expect(element.muted).toBe(true);
  });

  it('leaves an element the page muted as it was, and does not count it', () => {
    show();
    const element = new Audio();
    element.muted = true;
    playing(element);

    player().hear(ID, 'Song');

    expect(element.muted).toBe(true);
  });

  it('presses skip only while an ad is up', () => {
    show();
    expect(player().skipAd()).toBe('unclear');
    expect(skipped).toBe(0);

    advertElement();

    expect(player().skipAd()).toBe('ok');
    expect(skipped).toBe(1);
  });

  it('cannot press a locked skip button', () => {
    advertElement();
    find('control-button-skip-forward').setAttribute('disabled', '');

    expect(player().skipAd()).toBe('missing');
    expect(skipped).toBe(0);
  });

  // Last: the script says no more once left.
  it('falls silent when the window goes to another page, for good', () => {
    const element = heard();

    player().leave();
    expect(element.muted).toBe(true);
    player().hear(ID, 'Song');

    expect(element.muted).toBe(true);
  });
});
