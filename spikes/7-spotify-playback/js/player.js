// Runs in the player page before its own scripts. It reads what the player shows
// and presses the player's own buttons. It reads no keys, stream addresses or
// audio data, and no control does anything while an ad is up.
(() => {
  if (window.top !== window || window.__lumenSpike) return;

  // The player's media element may never be put in the document.
  const seen = new Set();
  const play = HTMLMediaElement.prototype.play;
  const pauseCall = HTMLMediaElement.prototype.pause;
  // The last media events, to tell a pause by the page from one by the browser.
  const trace = [];
  const record = (what, element) => {
    trace.push({
      ms: Math.round(performance.now()),
      what,
      at: element ? Number(element.currentTime.toFixed(3)) : null,
    });
    if (trace.length > 60) trace.shift();
  };
  const EVENTS = [
    'play',
    'playing',
    'pause',
    'waiting',
    'stalled',
    'suspend',
    'emptied',
    'ended',
    'error',
    'encrypted',
    'waitingforkey',
  ];
  const watch = (element) => {
    if (seen.has(element)) return;
    seen.add(element);
    for (const name of EVENTS) element.addEventListener(name, () => record(name, element));
  };
  HTMLMediaElement.prototype.play = function (...args) {
    watch(this);
    record('play() called', this);
    const result = play.apply(this, args);
    result?.catch((error) => record(`play() rejected: ${error.name}`, this));
    return result;
  };
  HTMLMediaElement.prototype.pause = function (...args) {
    record('pause() called by the page', this);
    return pauseCall.apply(this, args);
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

  const AD_ELEMENTS = [
    'ad-controls',
    'ad-link',
    'ad-companion-card',
    'context-item-info-ad-subtitle',
    'context-item-info-ad-title',
    'track-info-advertiser',
  ];
  const AD_WORDS = /advertisement|reklame|annonce/i;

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
      track_id: trackId,
      music_link: musicLink,
      title: text(
        widget && (find('context-item-info-title', widget) || find('context-item-link', widget)),
      ),
      artist: text(
        widget &&
          (find('context-item-info-subtitles', widget) ||
            find('now-playing-widget-v2-byline', widget)),
      ),
    };
  };

  const adSignals = () => {
    const root = bar();
    const skip = root && find('control-button-skip-forward', root);
    const progress = root && find('playback-progressbar', root);
    const range = progress?.querySelector('input[type="range"]');
    const titles = `${document.title} ${navigator.mediaSession?.metadata?.title ?? ''}`;
    return {
      testids: root ? AD_ELEMENTS.filter((id) => find(id, root)) : [],
      title_says_ad: AD_WORDS.test(titles),
      skip_disabled: disabled(skip),
      seek_disabled: disabled(range) || disabled(progress),
    };
  };

  const media = () => {
    const all = [...new Set([...seen, ...document.querySelectorAll('audio, video')])].filter(
      (element) => !element.muted,
    );
    const decoded = (element) => element.webkitAudioDecodedByteCount || 0;
    const chosen =
      all.find((element) => !element.paused && decoded(element) > 0) ||
      all.find((element) => !element.paused) ||
      all.filter((element) => decoded(element) > 0).pop();
    if (!chosen) return null;
    return {
      paused: chosen.paused,
      current_time: chosen.currentTime,
      decoded_bytes: decoded(chosen),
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

  // True only when the player clearly shows a song and no sign of an ad.
  const onSong = () => {
    const ad = adSignals();
    return nowPlaying().music_link && ad.testids.length === 0;
  };
  // True when it is safe to start a song: a song is up, or nothing at all.
  const adFree = () => {
    if (adSignals().testids.length > 0) return false;
    const now = nowPlaying();
    return now.music_link || now.title === null;
  };

  const press = (id) => {
    record(`pressed ${id}`);
    const button = bar() && find(id, bar());
    if (!button || disabled(button)) return 'missing';
    button.click();
    return 'ok';
  };

  let widevine = null;

  window.__lumenSpike = {
    state() {
      return {
        ready: document.readyState === 'complete',
        path: location.pathname,
        logged_out: !!find('login-button'),
        upgrade_button: !!find('upgrade-button'),
        challenge: challenge(),
        has_player: !!find('now-playing-bar'),
        play_button: !!find('play-button', find('action-bar-row') || document.createElement('div')),
        ...nowPlaying(),
        shown_position: clock(text(find('playback-position'))),
        shown_duration: clock(text(find('playback-duration'))),
        media: media(),
        ad: adSignals(),
      };
    },
    // Element names only, to repair selectors when the page changes.
    testids() {
      return [...new Set([...document.querySelectorAll('[data-testid]')].map((e) => e.dataset.testid))]
        .sort()
        .slice(0, 150);
    },
    // For a failed run: element names in the now-playing area and the counters of
    // every media element. No addresses, text or audio data.
    diagnostics() {
      const widget = find('now-playing-widget-v2') || find('now-playing-widget');
      return {
        widget: widget
          ? [...widget.querySelectorAll('[data-testid]')].map((e) => e.dataset.testid)
          : null,
        play_label_pressed: bar()
          ? (find('control-button-playpause', bar())?.getAttribute('aria-label') ?? null)
          : null,
        trace,
        visibility: document.visibilityState,
        media: [...new Set([...seen, ...document.querySelectorAll('audio, video')])].map((e) => ({
          tag: e.tagName,
          in_page: e.isConnected,
          muted: e.muted,
          paused: e.paused,
          ended: e.ended,
          current_time: e.currentTime,
          ready_state: e.readyState,
          decoded_bytes: e.webkitAudioDecodedByteCount || 0,
          error_code: e.error?.code ?? null,
        })),
      };
    },
    // Asks the browser whether Widevine exists. No licence is requested.
    environment() {
      if (widevine === null) {
        widevine = 'pending';
        const config = [
          {
            initDataTypes: ['cenc'],
            audioCapabilities: [{ contentType: 'audio/mp4; codecs="mp4a.40.2"' }],
          },
        ];
        navigator.requestMediaKeySystemAccess('com.widevine.alpha', config).then(
          () => (widevine = 'available'),
          (error) => (widevine = `unavailable (${error.name})`),
        );
      }
      return {
        widevine,
        visibility: document.visibilityState,
        user_agent: navigator.userAgent,
        host: location.host,
        has_login_form: !!(find('login-username') || document.querySelector('form input')),
      };
    },
    open(path) {
      history.pushState({}, '', path);
      dispatchEvent(new PopStateEvent('popstate', { state: history.state }));
      return 'ok';
    },
    playPage() {
      if (!adFree()) return 'ad';
      const row = find('action-bar-row');
      const button = row && find('play-button', row);
      if (!button) return 'missing';
      // The page can start a song by itself, and the button would pause it.
      const sound = media();
      if (sound && !sound.paused) {
        record('already playing, nothing pressed');
        return 'ok';
      }
      record('pressed the page play button');
      button.click();
      return 'ok';
    },
    toggle() {
      return onSong() ? press('control-button-playpause') : 'ad';
    },
    next() {
      return onSong() ? press('control-button-skip-forward') : 'ad';
    },
    seek(fraction, method) {
      if (!onSong()) return 'ad';
      const progress = bar() && find('playback-progressbar', bar());
      if (!progress) return 'missing';
      if (method === 'range') {
        const input = progress.querySelector('input[type="range"]');
        if (!input) return 'missing';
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
      for (const type of ['pointerdown', 'mousedown', 'pointermove', 'mousemove', 'pointerup', 'mouseup']) {
        const Kind = type.startsWith('pointer') ? PointerEvent : MouseEvent;
        track.dispatchEvent(new Kind(type, init));
      }
      return 'ok';
    },
  };
})();
