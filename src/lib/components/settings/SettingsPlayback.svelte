<script lang="ts">
  import EqualizerControl from './EqualizerControl.svelte';
  import type { AudioSettingsStore } from '../../stores/audioSettings.svelte';
  import type { TrayStore } from '../../stores/tray.svelte';
  import type { UpdatesStore } from '../../stores/updates.svelte';

  interface Props {
    audioSettings: AudioSettingsStore;
    updates: UpdatesStore;
    tray: TrayStore;
    privateSession?: boolean;
    onprivatesession?: (enabled: boolean) => void | Promise<void>;
  }

  let { audioSettings, updates, tray, privateSession = false, onprivatesession }: Props = $props();

  const uid = $props.id();
  const loudnessId = `${uid}-loudness`;
  const crossfadeId = `${uid}-crossfade`;
  const audioDeviceId = `${uid}-audio-device`;
  const privateSessionId = `${uid}-private-session`;
  const ytdlpId = `${uid}-ytdlp`;
  const libraryUpdateId = `${uid}-library-update`;
  const trayId = `${uid}-tray`;

  const MIN_CROSSFADE = 1;
  const MAX_CROSSFADE = 12;
  const DEFAULT_CROSSFADE = 5;

  const crossfadeSecs = $derived(audioSettings.crossfadeSecs ?? 0);
  const crossfadeOn = $derived(crossfadeSecs > 0);
  /** The length while the slider is dragged, before it is sent. */
  let draft = $state<number | null>(null);
  /** What the switch brings back after it was turned off. */
  let lastSecs = $state(DEFAULT_CROSSFADE);
  $effect(() => {
    if (crossfadeSecs > 0) lastSecs = crossfadeSecs;
  });
  const shownSecs = $derived(draft ?? (crossfadeOn ? crossfadeSecs : lastSecs));
  const fill = $derived(((shownSecs - MIN_CROSSFADE) / (MAX_CROSSFADE - MIN_CROSSFADE)) * 100);

  const deviceOptions = $derived.by(() => {
    const list =
      audioSettings.audioDevices.length > 0
        ? audioSettings.audioDevices
        : [{ name: 'auto', description: 'Autoselect device' }];
    const current = audioSettings.audioDevice;
    if (current && !list.some((device) => device.name === current)) {
      return [...list, { name: current, description: current }];
    }
    return list;
  });
</script>

<section class="mt-9" aria-labelledby="settings-library-updates">
  <h2 id="settings-library-updates" class="shelf-title mb-2">Library updates</h2>
  <div class="settings-card">
  <div class="setting">
    <div>
      <label for="{libraryUpdateId}-switch" class="setting-label font-semibold">
        Update library in the background
      </label>
      <p id="{libraryUpdateId}-detail" class="text-ink-faint mt-1 text-sm">
        Every few hours Lumen adds new liked songs and playlists from your imported services, one
        at a time. Nothing is removed. Existing playlists are only re-read when you pull new songs
        on their page. Spotify is skipped unless signed in.
      </p>
    </div>
    <input
      id="{libraryUpdateId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{libraryUpdateId}-detail"
      checked={updates.libraryAutoUpdate ?? true}
      disabled={updates.libraryAutoUpdate === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await updates.setLibraryAutoUpdate(toggle.checked);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = updates.libraryAutoUpdate ?? true;
      }}
    />
  </div>
  </div>
</section>

<section class="mt-9" aria-labelledby="settings-playback">
  <h2 id="settings-playback" class="shelf-title mb-2">Playback</h2>
  <div class="settings-card">
  <div class="setting">
    <div>
      <label for="{loudnessId}-switch" class="setting-label font-semibold">
        Normalize loudness
      </label>
      <p id="{loudnessId}-detail" class="text-ink-faint mt-1 text-sm">
        Evens out loudness across tracks. Applies to YouTube Music and SoundCloud playback via
        libmpv.
      </p>
    </div>
    <input
      id="{loudnessId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{loudnessId}-detail"
      checked={audioSettings.loudnessNormalization ?? false}
      disabled={audioSettings.loudnessNormalization === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await audioSettings.setLoudnessNormalization(toggle.checked);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = audioSettings.loudnessNormalization ?? false;
      }}
    />
  </div>
  <EqualizerControl
    equalizer={audioSettings.equalizer}
    onchange={(next) => void audioSettings.setEqualizer(next)}
  />
  <div class="setting">
    <div class="crossfade">
      <label for="{crossfadeId}-switch" class="setting-label font-semibold">
        Crossfade songs
      </label>
      <p id="{crossfadeId}-detail" class="text-ink-faint mt-1 text-sm">
        Fades the end of a song into the start of the next. Applies to YouTube Music, SoundCloud
        and matched Spotify tracks, not to Spotify's own web player.
      </p>
      {#if crossfadeOn}
        <div class="crossfade-length">
          <input
            type="range"
            class="slider"
            aria-label="Crossfade length"
            aria-valuetext="{shownSecs} s"
            min={MIN_CROSSFADE}
            max={MAX_CROSSFADE}
            step="1"
            value={shownSecs}
            style:--fill="{fill}%"
            oninput={(event) => (draft = Number(event.currentTarget.value))}
            onchange={async (event) => {
              const slider = event.currentTarget;
              draft = Number(slider.value);
              await audioSettings.setCrossfadeSecs(draft);
              draft = null;
              // A refused change leaves the store as it was; the slider follows it.
              slider.value = String(audioSettings.crossfadeSecs ?? shownSecs);
            }}
          />
          <output class="crossfade-value text-ink-soft text-sm" aria-hidden="true">
            {shownSecs} s
          </output>
        </div>
      {/if}
    </div>
    <input
      id="{crossfadeId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{crossfadeId}-detail"
      checked={crossfadeOn}
      disabled={audioSettings.crossfadeSecs === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await audioSettings.setCrossfadeSecs(toggle.checked ? lastSecs : 0);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = (audioSettings.crossfadeSecs ?? 0) > 0;
      }}
    />
  </div>
  <div class="setting">
    <div>
      <label for="{audioDeviceId}-select" class="setting-label font-semibold">
        Audio output device
      </label>
      <p id="{audioDeviceId}-detail" class="text-ink-faint mt-1 text-sm">
        Choose where YouTube Music and SoundCloud audio plays via libmpv. Falls back to the
        system default if the saved device is unplugged.
      </p>
    </div>
    <select
      id="{audioDeviceId}-select"
      class="setting-select"
      aria-describedby="{audioDeviceId}-detail"
      value={audioSettings.audioDevice ?? 'auto'}
      disabled={audioSettings.audioDevice === null}
      onchange={async (event) => {
        const select = event.currentTarget;
        await audioSettings.setAudioDevice(select.value);
        // A refused change leaves the store as it was; the selector follows it.
        select.value = audioSettings.audioDevice ?? 'auto';
      }}
    >
      {#each deviceOptions as device (device.name)}
        <option value={device.name}>{device.description}</option>
      {/each}
    </select>
  </div>
  <div class="setting">
    <div>
      <label for="{privateSessionId}-switch" class="setting-label font-semibold">
        Private session
      </label>
      <p id="{privateSessionId}-detail" class="text-ink-faint mt-1 text-sm">
        Pause play history recording for this session so background or sleep listening does not
        affect recommendations or stats. Resets when Lumen restarts.
      </p>
    </div>
    <input
      id="{privateSessionId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{privateSessionId}-detail"
      checked={privateSession}
      disabled={!onprivatesession}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await onprivatesession?.(toggle.checked);
        toggle.checked = privateSession;
      }}
    />
  </div>
  <div class="setting">
    <div>
      <label for="{ytdlpId}-switch" class="setting-label font-semibold">
        Update yt-dlp automatically
      </label>
      <p id="{ytdlpId}-detail" class="text-ink-faint mt-1 text-sm">
        Once a day Lumen looks for a newer yt-dlp on GitHub, checks it and uses it. The bundled
        copy stays as the fallback.
      </p>
    </div>
    <input
      id="{ytdlpId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{ytdlpId}-detail"
      checked={updates.ytdlpAutoUpdate ?? true}
      disabled={updates.ytdlpAutoUpdate === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await updates.setYtdlpAutoUpdate(toggle.checked);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = updates.ytdlpAutoUpdate ?? true;
      }}
    />
  </div>
  <div class="setting">
    <div>
      <label for="{trayId}-switch" class="setting-label font-semibold">
        Keep playing in the tray when the window is closed
      </label>
      <p id="{trayId}-detail" class="text-ink-faint mt-1 text-sm">
        Closing the window leaves Lumen in the notification area, so the music goes on. Quit Lumen
        from the tray icon's menu.
      </p>
    </div>
    <input
      id="{trayId}-switch"
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby="{trayId}-detail"
      checked={tray.closeToTray ?? true}
      disabled={tray.closeToTray === null}
      onchange={async (event) => {
        const toggle = event.currentTarget;
        await tray.setCloseToTray(toggle.checked);
        // A refused change leaves the store as it was; the box follows it.
        toggle.checked = tray.closeToTray ?? true;
      }}
    />
  </div>
  </div>
</section>

<style>
  .setting {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
    padding-block: 0.75rem;
  }

  .crossfade {
    flex: 1;
    min-width: 0;
  }

  .crossfade-length {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin-top: 0.75rem;
  }

  .crossfade-value {
    min-width: 2.5rem;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .setting + .setting {
    border-top: 1px solid var(--color-edge);
  }
</style>
