// The script's own muting in Spotify's web player: an element is silent from the
// moment it plays until Rust says the song asked for is what plays, and falls
// silent again at once when an ad or another song shows. Run against a stand-in
// of the page with stand-in ads.
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import script from '../src-tauri/src/sources/spotify/web_player/player.js?raw';

const ID = '4uLU6hMCjMI75M1A2tKUQC';
const OTHER = '7ouMYWpwJ422jRcDASZB7P';

interface Player {
  state(volume: number): {
    media: { paused: boolean } | null;
    epoch: number;
    shown_position: number | null;
    shown_duration: number | null;
  };
  hear(id: string, title: string, epoch: number): void;
  skipAd(): string;
  leave(): void;
}

const player = () => (window as unknown as { __lumenPlayer: Player }).__lumenPlayer;

/** Rust's word, on a read made just now. */
const say = (title = 'Song') => player().hear(ID, title, player().state(1).epoch);

/** Whether each element was muted as the browser was asked to play it. */
const mutedAtPlay: boolean[] = [];
let skipped = 0;

const find = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement;

/** The bar with a title and nothing that names a song. */
function unnamed(title = 'Advertisement') {
  find('now-playing-widget').innerHTML =
    `<span data-testid="context-item-info-title">${title}</span>`;
}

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
  say();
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

    say();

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
    ['an unnamed ad', () => unnamed()],
  ])('does not take the word while the page shows %s', (_, change) => {
    show();
    const element = playing();
    change();

    say();

    expect(element.muted).toBe(true);
  });

  it.each([
    ['an ad element', advertElement],
    ['another song', () => show(OTHER, 'Song')],
    ['another title', () => show(ID, 'Another song')],
    ['an unnamed ad', () => unnamed()],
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
    say();
    expect(element.muted).toBe(false);
  });

  it.each(['playing', 'timeupdate'])('mutes on %s before the observer has run', (name) => {
    const element = heard();
    show(OTHER);

    fire(element, name);

    expect(element.muted).toBe(true);
  });

  it('falls silent as a song ends', () => {
    const element = heard();

    fire(element, 'ended');

    expect(element.muted).toBe(true);
  });

  it.each<[string, (element: HTMLAudioElement) => unknown]>([
    ['the song ends', (element) => fire(element, 'ended')],
    ['the element starts over', (element) => fire(element, 'play')],
    ['a new source loads', (element) => fire(element, 'loadstart')],
    ['the source is dropped', (element) => fire(element, 'emptied')],
    [
      'a call to play again',
      (element) => {
        Object.defineProperty(element, 'paused', { configurable: true, get: () => true });
        void element.play();
      },
    ],
    ['a new element', () => new Audio()],
    [
      'an element the page wrote into the document',
      () => document.body.insertAdjacentHTML('beforeend', '<audio></audio>'),
    ],
    [
      'another song that has gone again',
      async () => {
        say();
        show(OTHER);
        await settled();
        show();
      },
    ],
  ])('refuses a word read before %s', async (_, change) => {
    show();
    const element = playing();
    const { epoch } = player().state(1);

    await change(element);
    player().hear(ID, 'Song', epoch);

    expect([...document.querySelectorAll('audio'), element].map((one) => one.muted)).not.toContain(
      false,
    );
    say();
    expect(element.muted).toBe(false);
  });

  it.each(['Reklame', 'Annonce', 'Advertisement'])(
    'takes a named song called %s for a song',
    async (title) => {
      show(ID, title);
      document.title = `${title} - Band`;
      vi.stubGlobal('navigator', { mediaSession: { metadata: { title } } });
      const element = playing();

      say(title);
      await settled();

      expect(element.muted).toBe(false);
      expect(player().skipAd()).toBe('unclear');
      expect(skipped).toBe(0);
    },
  );

  it('pays no heed to an ad title left over while the song is named', () => {
    const element = heard();
    document.title = 'Advertisement';

    fire(element, 'timeupdate');

    expect(element.muted).toBe(false);
    expect(player().skipAd()).toBe('unclear');
  });

  it('presses skip for an ad word in a title while no song is named', () => {
    unnamed('Spotify');
    document.title = 'Advertisement';

    expect(player().skipAd()).toBe('ok');
    expect(skipped).toBe(1);
  });

  // What a page title may call an ad, by the language of the web player.
  const adWords: [string, string][] = [
    ['English', 'Advertisement'],
    ['Danish', 'Reklame'],
    ['Danish', 'Annonce'],
    ['Swedish', 'Annons'],
    ['German', 'Werbung'],
    ['Dutch', 'Advertentie'],
    ['French', 'Publicité'],
    ['French, decomposed', 'Publicité'.normalize('NFD')],
    ['Spanish', 'Anuncio'],
    ['Portuguese', 'Anúncio'],
    ['Italian', 'Pubblicità'],
    ['Polish', 'Reklama'],
    ['Finnish', 'Mainos'],
    ['Turkish', 'Reklam'],
    ['Greek', 'Διαφήμιση'],
    ['Russian', 'РЕКЛАМА'],
    ['Japanese', '広告'],
    ['Simplified Chinese', '广告'],
    ['Traditional Chinese', '廣告'],
    ['Korean', '광고'],
    ['Arabic', 'إعلان'],
    ['Hebrew', 'פרסומת'],
    ['Hindi', 'विज्ञापन'],
    ['Thai', 'โฆษณา'],
    ['Vietnamese', 'Quảng cáo'],
    ['Indonesian', 'Iklan'],
  ];

  it.each(adWords)('mutes and skips an unnamed ad in %s: %s', async (_, word) => {
    const element = heard();

    unnamed('Spotify');
    document.title = `Spotify – ${word}`;
    await settled();

    expect(element.muted).toBe(true);
    say();
    expect(element.muted).toBe(true);
    expect(player().skipAd()).toBe('ok');
    expect(skipped).toBe(1);
  });

  it.each(adWords)('mutes and skips an ad by its elements in %s: %s', async (_, word) => {
    const element = heard();

    document.title = word;
    advertElement();
    await settled();

    expect(element.muted).toBe(true);
    expect(player().skipAd()).toBe('ok');
    expect(skipped).toBe(1);
  });

  it.each([
    ['English', '1:05', '-2:00'],
    ['Danish', '1.05', '−2.00'],
    ['Arabic', '‏١:٠٥', '؜-٣:٠٥'],
    ['Persian', '۱:۰۵', '‎−۳:۰۵'],
  ])('reads the shown times as %s writes them', (language, position, left) => {
    document.body.insertAdjacentHTML(
      'beforeend',
      `<span data-testid="playback-position">${position}</span>
       <span data-testid="playback-duration">${left}</span>`,
    );

    // The length is the position and what is left.
    const rest = language === 'English' || language === 'Danish' ? 120 : 185;
    expect(player().state(1)).toMatchObject({ shown_position: 65, shown_duration: 65 + rest });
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

  const made: [string, () => HTMLMediaElement][] = [
    ['new Audio()', () => new Audio()],
    ['an audio element', () => document.createElement('audio')],
    ['a video element', () => document.createElement('video')],
  ];

  it.each(made)('mutes %s as it is made, before any call to play', (_, make) => {
    show();

    const element = make();

    expect(element.muted).toBe(true);
    element.muted = false;
    fire(element, 'volumechange');
    expect(element.muted).toBe(true);
    say();
    expect(element.muted).toBe(false);
  });

  it.each(made)('leaves %s the page muted as it was', (_, make) => {
    show();
    const element = make();
    element.muted = true;
    playing(element as HTMLAudioElement);

    say();

    expect(element.muted).toBe(true);
  });

  it('unmutes an element it muted even if the page writes the mute back once it plays', () => {
    show();
    const element = playing();
    element.muted = true;

    say();

    expect(element.muted).toBe(false);
  });

  it('makes other elements as before', () => {
    expect(document.createElement('div')).toBeInstanceOf(HTMLDivElement);
    expect(new Audio('about:blank')).toBeInstanceOf(HTMLAudioElement);
    expect(new Audio()).toBeInstanceOf(Audio);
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

    const { epoch } = player().state(1);

    player().leave();
    expect(element.muted).toBe(true);
    player().hear(ID, 'Song', epoch + 1);

    expect(element.muted).toBe(true);
  });
});
