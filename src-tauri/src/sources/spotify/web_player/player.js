// Runs in Spotify's web player before its own scripts. It reads what the player
// shows and presses the player's own buttons. It reads no keys, stream addresses
// or audio data. While an ad is up the only button it presses is the player's
// own skip. It also keeps the volume slider at its top during ads (the ad itself
// stays muted), so the song after the ad is not quieter than Lumen's volume.
//
// Every media element is muted here until Rust says the song asked for is what
// plays, and again at once when the page shows an ad or anything else, so that
// nothing is heard in the time between two of Rust's reads. Rust mutes the
// window as well.
//
// Rust's word rests on a read, so it names the epoch of that read: it is refused
// if anything that may be heard has changed since.
(() => {
  if (window.top !== window || window.__lumenPlayer) return;

  // The player's media element may never be put in the document.
  const seen = new Set();
  // How many media elements have played to their end.
  let ends = 0;
  // The volume Lumen last asked for.
  let level = null;
  // The song Rust last said may be heard, under the title it read; null once the
  // page has shown anything else.
  let allowed = null;
  // Goes up with each such change.
  let epoch = 0;
  // The elements that word covers.
  const covered = new WeakSet();
  // The elements muted here, which alone are unmuted again.
  const held = new WeakSet();

  const vol = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'volume');
  const setLevel = (element) => {
    if (level === null || !vol) return;
    if (vol.get.call(element) !== level) vol.set.call(element, level);
  };
  const silence = (element) => {
    covered.delete(element);
    if (element.muted) return;
    element.muted = true;
    held.add(element);
  };
  const release = (element) => {
    covered.add(element);
    if (held.delete(element)) element.muted = false;
  };
  const watch = (element) => {
    if (seen.has(element)) return;
    seen.add(element);
    epoch += 1;
    silence(element);
    if (vol) {
      Object.defineProperty(element, 'volume', {
        configurable: true,
        get: () => vol.get.call(element),
        set: (value) => {
          const target = level !== null ? level : value;
          if (vol.get.call(element) !== target) vol.set.call(element, target);
        },
      });
      setLevel(element);
    }
    // What ends, starts or changes needs Rust's word again.
    element.addEventListener('ended', () => {
      ends += 1;
      hush();
    });
    for (const name of ['play', 'loadstart', 'emptied']) {
      element.addEventListener(name, () => {
        if (name === 'play') delete element.muted;
        epoch += 1;
        silence(element);
      });
    }
    for (const name of ['playing', 'timeupdate']) element.addEventListener(name, () => guard());
    element.addEventListener('volumechange', () => {
      if (!element.muted && !covered.has(element)) silence(element);
    });
  };
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function (...args) {
    watch(this);
    delete this.muted;
    if (this.paused) {
      epoch += 1;
      silence(this);
    }
    setLevel(this);
    return play.apply(this, args);
  };
  // One set to start by itself needs no call to play, in the document or not, so
  // a new element is muted as it is made. Until it first plays, a mute of the
  // page's own is noted: such an element is not unmuted here.
  const muted = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'muted');
  const made = (element) => {
    watch(element);
    Object.defineProperty(element, 'muted', {
      configurable: true,
      get: () => muted.get.call(element),
      set: (value) => {
        if (value) held.delete(element);
        muted.set.call(element, value);
      },
    });
  };
  window.Audio = new Proxy(window.Audio, {
    construct(target, args, newTarget) {
      const element = Reflect.construct(target, args, newTarget);
      made(element);
      return element;
    },
  });
  const create = Document.prototype.createElement;
  Document.prototype.createElement = function (...args) {
    const element = create.apply(this, args);
    if (element instanceof HTMLMediaElement) made(element);
    return element;
  };
  // An element in the page can start without a call to play.
  for (const name of ['play', 'loadstart', 'playing']) {
    document.addEventListener(
      name,
      (event) => {
        if (event.target instanceof HTMLMediaElement) watch(event.target);
      },
      true,
    );
  }

  const find = (id, root = document) => root.querySelector(`[data-testid="${id}"]`);
  const text = (element) => element?.textContent?.trim() || null;
  const bar = () => find('now-playing-bar');
  const disabled = (element) =>
    !!element && (element.disabled === true || element.getAttribute('aria-disabled') === 'true');

  // The zero of the other digits a time may be written in: Arabic, Persian,
  // Devanagari, Bengali and Thai.
  const ZEROS = [0x660, 0x6f0, 0x966, 0x9e6, 0xe50];
  const ascii = (digit) => {
    const code = digit.codePointAt(0);
    const zero = ZEROS.find((first) => code >= first && code <= first + 9);
    return zero === undefined ? digit : String(code - zero);
  };
  // A time without the unseen marks that set its direction, and with a plain
  // minus.
  const plain = (value) =>
    value
      ?.replace(/\p{Cf}/gu, '')
      .replace(/\p{Nd}/gu, ascii)
      .replace(/−/g, '-')
      .trim();
  const clock = (value) => {
    // Some languages, such as Danish, part a time with a full stop.
    const parts = plain(value)?.replace('-', '').split(/[:.]/).map(Number);
    if (!parts || parts.some(Number.isNaN)) return null;
    return parts.reduce((total, part) => total * 60 + part, 0);
  };
  // The length can be shown as the time that is left, with a minus.
  const length = () => {
    const shown = plain(text(find('playback-duration')));
    const value = clock(shown);
    if (value === null || !shown.startsWith('-')) return value;
    const position = clock(text(find('playback-position')));
    return position === null ? null : position + value;
  };

  const AD_ELEMENTS = [
    'ad-controls',
    'ad-link',
    'ad-companion-card',
    'context-item-info-ad-subtitle',
    'context-item-info-ad-title',
    'track-info-advertiser',
  ];
  // What a title may call an ad, in the language of the web player. Only a help
  // beside the elements above. English; Danish, Norwegian and Swedish (with
  // "reklam" also Polish, Czech and Turkish); German, Dutch, French, Spanish,
  // Portuguese, Italian, Finnish, Icelandic, Hungarian, Romanian, Indonesian and
  // Vietnamese; Greek, Russian, Chinese, Japanese, Korean, Arabic, Hebrew, Hindi
  // and Thai.
  const AD_WORDS = new RegExp(
    [
      'advertisement|reklam|annonce|annons',
      'werbung|werbeanzeige|advertentie|reclame|publicité|publicidad|anuncio',
      'publicidade|anúncio|pubblicità|mainos|auglýsing|hirdetés|reclamă|iklan|quảng cáo',
      'διαφ[ήη]μιση|реклама|广告|廣告|広告|광고|إعلان|פרסומת|विज्ञापन|โฆษณา',
    ].join('|'),
    'iu',
  );

  // The fibers React shows now, from its host root down to the one of `node`, or
  // null if that is not certain. The fiber kept on a node is not repointed on an
  // update, so it and the parents it names can be the ones from before.
  const shownPath = (node) => {
    const key = Object.keys(node).find((name) => name.startsWith('__reactFiber$'));
    // Both versions of the node's fiber and of each of its parents.
    const kin = new Set();
    let top = null;
    for (let fiber = key ? node[key] : null; fiber; fiber = fiber.return) {
      kin.add(fiber).add(fiber.alternate);
      top = fiber;
    }
    // The root of the tree says which version of its host root is shown. Only
    // child links lead down from there, never a parent link that may be old.
    let fiber = top?.stateNode?.current;
    if (!fiber || !kin.has(fiber)) return null;
    const path = [fiber];
    while (fiber.stateNode !== node) {
      fiber = fiber.child;
      while (fiber && !kin.has(fiber)) fiber = fiber.sibling;
      if (!fiber) return null;
      path.push(fiber);
    }
    return path;
  };

  // The signed-in page links the song's title to its album. The id comes from
  // what React draws that title with: the nearest `uri` property above the link,
  // never one from outside the widget. For a song Spotify plays another copy of,
  // the player gives the address of the one that was asked for.
  const titleId = (widget) => {
    const link = find('context-item-link', widget);
    const path = (link && shownPath(link)) || [];
    for (const fiber of path.reverse()) {
      if (fiber.stateNode === widget) break;
      const uri = fiber.memoizedProps?.uri;
      if (uri === undefined) continue;
      const match = String(uri).match(/^spotify:track:([A-Za-z0-9]{22})$/);
      return match ? match[1] : null;
    }
    return null;
  };

  const nowPlaying = () => {
    // The logged-in page has the v2 widget, with other names inside it.
    const widget = find('now-playing-widget-v2') || find('now-playing-widget') || bar();
    const links = widget ? [...widget.querySelectorAll('a[href]')] : [];
    let trackId = null;
    let musicLink = false;
    for (const link of links) {
      const href = link.getAttribute('href') || '';
      const match = href.match(/(?:\/track\/|spotify(?::|%3A)track(?::|%3A))([A-Za-z0-9]{22})/i);
      if (match) trackId = match[1];
      if (match || /^\/(album|track)\//.test(href)) musicLink = true;
    }
    return {
      track_id: trackId ?? (widget && titleId(widget)),
      music_link: musicLink,
      title: text(
        widget && (find('context-item-info-title', widget) || find('context-item-link', widget)),
      ),
    };
  };

  const adSignals = () => {
    const root = bar();
    const skip = root && find('control-button-skip-forward', root);
    const titles = `${document.title} ${navigator.mediaSession?.metadata?.title ?? ''}`;
    return {
      testids: root ? AD_ELEMENTS.filter((id) => find(id, root)) : [],
      title_says_ad: AD_WORDS.test(titles.normalize('NFC')),
      skip_disabled: disabled(skip),
    };
  };

  // An ad that says it is one, by its own elements, or in a title while no song
  // is named: a song or artist may carry such a word. A locked skip button alone
  // does not.
  const namesAd = () => {
    const ad = adSignals();
    return ad.testids.length > 0 || (ad.title_says_ad && !nowPlaying().track_id);
  };

  const elements = () => [...new Set([...seen, ...document.querySelectorAll('audio, video')])];

  const media = () => {
    // One the page muted itself is not the one the sound comes from.
    const all = elements().filter((element) => !element.muted || held.has(element));
    const decoded = (element) => element.webkitAudioDecodedByteCount || 0;
    const chosen =
      all.find((element) => !element.paused && decoded(element) > 0) ||
      all.find((element) => !element.paused) ||
      all.filter((element) => decoded(element) > 0).pop();
    if (!chosen) return null;
    return {
      paused: chosen.paused,
      current_time: chosen.currentTime,
      error_code: chosen.error?.code ?? null,
    };
  };

  const challenge = () =>
    [...document.querySelectorAll('iframe[src]')].some(
      (frame) =>
        /recaptcha\/.*bframe|hcaptcha\.com\/.*challenge|arkoselabs|challenge\.spotify\.com/.test(
          frame.src,
        ) &&
        frame.getBoundingClientRect().height > 100 &&
        getComputedStyle(frame).visibility !== 'hidden',
    );

  const pageButton = () => {
    const row = find('action-bar-row');
    return row && find('play-button', row);
  };

  // True only when the player clearly shows this song and no sign of an ad. With
  // the song named, an ad word in a title does not count.
  const onSong = (id) => {
    const ad = adSignals();
    return nowPlaying().track_id === id && ad.testids.length === 0 && !ad.skip_disabled;
  };

  const hush = () => {
    epoch += 1;
    allowed = null;
    for (const element of elements()) silence(element);
  };
  const clear = ({ id, title }) => {
    const now = nowPlaying();
    return onSong(id) && now.music_link && now.title === title;
  };
  // Runs on every change of the page and its media. It only ever mutes.
  const guard = () => {
    if (allowed && !clear(allowed)) hush();
  };
  new MutationObserver(guard).observe(document, {
    subtree: true,
    childList: true,
    attributes: true,
    characterData: true,
  });

  const press = (button) => {
    if (!button || disabled(button)) return 'missing';
    button.click();
    return 'ok';
  };
  const toggle = () => press(bar() && find('control-button-playpause', bar()));
  const sounding = () => media()?.paused === false;

  const maxPlayerVolume = () => {
    const vbar = bar() && find('volume-bar', bar());
    const input = vbar && vbar.querySelector('input[type="range"]');
    if (!input) return;
    const max = Number(input.max) || 1;
    const cur = Number(input.value);
    if (!Number.isFinite(max) || max <= 0 || (Number.isFinite(cur) && cur >= max - 1e-4)) return;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
    if (!setter) return;
    setter.call(input, String(max));
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  };

  // Set as the window goes to another page: this document says no more.
  let left = false;

  window.__lumenPlayer = {
    leave() {
      left = true;
      hush();
    },
    // Rust's word that the song it read, under that title and in that epoch, may
    // be heard. The page is looked at again first, as it may have moved on since.
    hear(id, title, read) {
      if (left) return;
      // An element not seen before is a change too.
      elements().forEach(watch);
      if (!clear({ id, title })) return hush();
      if (read !== epoch) return;
      allowed = { id, title };
      elements().forEach(release);
    },
    // The player's own skip, for an ad only: never for a song.
    skipAd() {
      if (!namesAd()) return 'unclear';
      return press(bar() && find('control-button-skip-forward', bar()));
    },
    state(volume) {
      if (left) return null;
      level = volume;
      if (volume > 0) maxPlayerVolume();
      for (const element of elements()) {
        watch(element);
        setLevel(element);
      }
      guard();
      return {
        epoch,
        path: location.pathname,
        logged_out: !!find('login-button'),
        challenge: challenge(),
        play_button: !!pageButton(),
        ...nowPlaying(),
        shown_position: clock(text(find('playback-position'))),
        shown_duration: length(),
        media: media(),
        ends,
        ad: adSignals(),
      };
    },
    // The track page's own play button. The page can start a song by itself, and
    // the button would pause it, so nothing is pressed while anything plays.
    start(id) {
      const now = nowPlaying();
      if (namesAd()) return 'ad';
      if (!now.music_link && now.title !== null) return 'unclear';
      if (!location.pathname.endsWith(`/track/${id}`)) return 'elsewhere';
      return sounding() ? 'playing' : press(pageButton());
    },
    resume(id) {
      if (!onSong(id)) return 'unclear';
      return sounding() ? 'playing' : toggle();
    },
    pause(id) {
      if (!onSong(id)) return 'unclear';
      return sounding() ? toggle() : 'paused';
    },
    seek(id, fraction) {
      if (!onSong(id)) return 'unclear';
      const progress = bar() && find('playback-progressbar', bar());
      if (!progress) return 'missing';
      const input = progress.querySelector('input[type="range"]');
      if (input) {
        const min = Number(input.min) || 0;
        const value = min + fraction * (Number(input.max) - min);
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        setter.call(input, String(Math.round(value)));
        input.dispatchEvent(new Event('input', { bubbles: true }));
        input.dispatchEvent(new Event('change', { bubbles: true }));
        return 'ok';
      }
      const track = find('progress-bar', progress) || progress;
      const box = track.getBoundingClientRect();
      if (box.width === 0) return 'missing';
      const init = {
        bubbles: true,
        cancelable: true,
        button: 0,
        buttons: 1,
        clientX: box.left + box.width * fraction,
        clientY: box.top + box.height / 2,
      };
      const events = ['pointerdown', 'mousedown', 'pointermove', 'mousemove', 'pointerup', 'mouseup'];
      for (const type of events) {
        const Kind = type.startsWith('pointer') ? PointerEvent : MouseEvent;
        track.dispatchEvent(new Kind(type, init));
      }
      return 'ok';
    },
  };
})();
