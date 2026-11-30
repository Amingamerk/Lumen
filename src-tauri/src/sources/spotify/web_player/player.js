// Runs in Spotify's web player before its own scripts. It reads what the player
// shows and presses the player's own buttons. It reads no keys, stream addresses
// or audio data, and no control does anything while an ad is up.
(() => {
  if (window.top !== window || window.__lumenPlayer) return;

  // The player's media element may never be put in the document.
  const seen = new Set();
  // How many media elements have played to their end.
  let ends = 0;
  // The volume Lumen last asked for.
  let level = null;
  const watch = (element) => {
    if (seen.has(element)) return;
    seen.add(element);
    element.addEventListener('ended', () => (ends += 1));
  };
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function (...args) {
    watch(this);
    if (level !== null) this.volume = level;
    return play.apply(this, args);
  };

  const find = (id, root = document) => root.querySelector(`[data-testid="${id}"]`);
  const text = (element) => element?.textContent?.trim() || null;
  const bar = () => find('now-playing-bar');
  const disabled = (element) =>
    !!element && (element.disabled === true || element.getAttribute('aria-disabled') === 'true');

  const clock = (value) => {
    const parts = value?.replace('-', '').split(':').map(Number);
    if (!parts || parts.some(Number.isNaN)) return null;
    return parts.reduce((total, part) => total * 60 + part, 0);
  };
  // The length can be shown as the time that is left, with a minus.
  const length = () => {
    const shown = text(find('playback-duration'));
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
  const AD_WORDS = /advertisement|reklame|annonce/i;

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
      title_says_ad: AD_WORDS.test(titles),
      skip_disabled: disabled(skip),
    };
  };

  const elements = () => [...new Set([...seen, ...document.querySelectorAll('audio, video')])];

  const media = () => {
    const all = elements().filter((element) => !element.muted);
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

  // True only when the player clearly shows this song and no sign of an ad.
  const onSong = (id) => {
    const ad = adSignals();
    return (
      nowPlaying().track_id === id &&
      ad.testids.length === 0 &&
      !ad.title_says_ad &&
      !ad.skip_disabled
    );
  };

  const press = (button) => {
    if (!button || disabled(button)) return 'missing';
    button.click();
    return 'ok';
  };
  const toggle = () => press(bar() && find('control-button-playpause', bar()));
  const sounding = () => media()?.paused === false;

  // Set as the window goes to another page: this document says no more.
  let left = false;

  window.__lumenPlayer = {
    leave() {
      left = true;
    },
    state(volume) {
      if (left) return null;
      level = volume;
      for (const element of elements()) element.volume = volume;
      return {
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
      const ad = adSignals();
      const now = nowPlaying();
      if (ad.testids.length > 0 || ad.title_says_ad) return 'ad';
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
