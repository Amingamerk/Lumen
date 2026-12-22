<!-- The player's controls. It shows what Rust says and asks Rust for changes. -->
<script lang="ts">
  import ArrowsInSimpleIcon from 'phosphor-svelte/lib/ArrowsInSimpleIcon';
  import ArrowsOutSimpleIcon from 'phosphor-svelte/lib/ArrowsOutSimpleIcon';
  import CheckIcon from 'phosphor-svelte/lib/CheckIcon';
  import MoonIcon from 'phosphor-svelte/lib/MoonIcon';
  import MusicNoteIcon from 'phosphor-svelte/lib/MusicNoteIcon';
  import PauseIcon from 'phosphor-svelte/lib/PauseIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import QueueIcon from 'phosphor-svelte/lib/QueueIcon';
  import RepeatIcon from 'phosphor-svelte/lib/RepeatIcon';
  import RepeatOnceIcon from 'phosphor-svelte/lib/RepeatOnceIcon';
  import ShuffleIcon from 'phosphor-svelte/lib/ShuffleIcon';
  import SkipBackIcon from 'phosphor-svelte/lib/SkipBackIcon';
  import SkipForwardIcon from 'phosphor-svelte/lib/SkipForwardIcon';
  import SlidersHorizontalIcon from 'phosphor-svelte/lib/SlidersHorizontalIcon';
  import SpeakerHifiIcon from 'phosphor-svelte/lib/SpeakerHifiIcon';
  import { releasePointerFocus } from '../focus';
  import { stageWords } from '../loading';
  import type { PlaybackStatus, RepeatMode } from '../ipc';
  import { usePlayback } from '../playback';
  import { playableSources, SOURCE_BADGES, SOURCE_NAMES } from '../sources';
  import type { AudioSettingsStore } from '../stores/audioSettings.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import CoverArt from './CoverArt.svelte';
  import LikeButton from './LikeButton.svelte';
  import RadioButton from './RadioButton.svelte';
  import SeekBar from './SeekBar.svelte';
  import SourceBadge from './SourceBadge.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import IconButton from './ui/IconButton.svelte';
  import LoadingRing from './ui/LoadingRing.svelte';
  import SecondsLeft from './ui/SecondsLeft.svelte';
  import { MenuState, type MenuItem } from './ui/menu.svelte';
  import Tooltip from './ui/Tooltip.svelte';
  import VolumeSlider from './VolumeSlider.svelte';

  interface Props {
    player: PlayerStore;
    library: LibraryStore;
    audioSettings?: AudioSettingsStore;
    queueOpen: boolean;
    ontogglequeue: () => void;
    nowPlayingOpen?: boolean;
    /** Without it there is no now playing view, and no button for one. */
    ontogglenowplaying?: () => void;
  }

  let {
    player,
    library,
    audioSettings,
    queueOpen,
    ontogglequeue,
    nowPlayingOpen = false,
    ontogglenowplaying,
  }: Props = $props();

  /** The statuses the controls alone do not tell apart. */
  const WORDS: Partial<Record<PlaybackStatus, string>> = {
    loading: 'Loading…',
    reconnecting: 'Reconnecting…',
    ended: 'Ended',
    error: 'Could not play',
  };

  const REPEAT_LABELS: Record<RepeatMode, string> = {
    off: 'Repeat',
    all: 'Repeat all',
    one: 'Repeat one',
  };

  const connected = usePlayback();

  const current = $derived(player.state?.current ?? null);
  /**
   * What the current song can play from. With more than one, the user picks,
   * unless it plays by itself outside the Queue.
   */
  const choices = $derived(
    current && !current.alone ? playableSources(current.track, connected()) : [],
  );
  const idle = $derived(current === null);
  /** Whose audio is playing, as Rust says. */
  const service = $derived(player.state?.service ?? null);
  const status = $derived(player.state?.status ?? 'idle');
  /** A stream is on its way: there is nothing to seek in yet. */
  const waiting = $derived(status === 'loading' || status === 'reconnecting');
  // While it waits it is about to play, so the button pauses.
  const playing = $derived(status === 'playing' || waiting);
  const seekable = $derived(!idle && !waiting && status !== 'error');
  const canNext = $derived(player.state?.canNext ?? false);
  const canPrevious = $derived(player.state?.canPrevious ?? false);
  const shuffle = $derived(player.state?.shuffle ?? false);
  const repeat = $derived(player.state?.repeat ?? 'off');

  const SLEEP_PRESETS = [15, 30, 45, 60] as const;
  const menu = new MenuState();

  const sleepTimer = $derived(player.sleepTimer);
  const sleepActive = $derived(sleepTimer.kind !== 'off');
  const sleepEndTime = $derived(
    sleepTimer.kind === 'until'
      ? new Date(sleepTimer.endsAtMs).toLocaleTimeString([], {
          hour: '2-digit',
          minute: '2-digit',
        })
      : null,
  );
  const sleepBadge = $derived(
    sleepTimer.kind === 'endOfTrack' ? 'End' : (sleepEndTime ?? ''),
  );
  const sleepLabel = $derived.by(() => {
    if (sleepTimer.kind === 'endOfTrack') return 'Sleep timer: end of track';
    if (sleepEndTime !== null) return `Sleep timer: until ${sleepEndTime}`;
    return 'Sleep timer';
  });

  const activeDevice = $derived(audioSettings?.audioDevice ?? 'auto');
  const activeDeviceName = $derived(
    audioSettings?.audioDevices.find((device) => device.name === activeDevice)?.description ??
      (activeDevice === 'auto' ? 'Autoselect device' : activeDevice),
  );

  // Asks Rust about the song that plays, once per song.
  $effect(() => {
    const id = current?.track.id;
    if (id) void library.watch([id]);
  });

  /** Runs a button's action and gives the keyboard back after a mouse click. */
  function press(event: MouseEvent, action: () => unknown) {
    releasePointerFocus(event);
    void action();
  }

  function anchorOf(target: HTMLElement | null) {
    const box = target?.getBoundingClientRect();
    return { x: box ? box.left : 0, y: box ? box.top : 0 };
  }

  function openMenuAt(anchor: { x: number; y: number }, label: string, items: MenuItem[]) {
    menu.open = {
      x: anchor.x,
      y: anchor.y,
      label,
      items,
    };
  }

  function openSleepMenuAt(anchor: { x: number; y: number }) {
    const items: MenuItem[] = SLEEP_PRESETS.map((minutes) => ({
      label: `${minutes} minutes`,
      onselect: () => void player.setSleepTimer({ kind: 'duration', minutes }),
    }));
    items.push({
      label: 'End of current track',
      Icon: sleepTimer.kind === 'endOfTrack' ? CheckIcon : undefined,
      onselect: () => void player.setSleepTimer({ kind: 'endOfTrack' }),
    });
    const offLabel =
      sleepTimer.kind === 'until'
        ? `Turn off (${Math.max(1, Math.ceil((sleepTimer.endsAtMs - Date.now()) / 60_000))} min left)`
        : 'Turn off';
    items.push({
      label: offLabel,
      separated: true,
      disabled: !sleepActive,
      onselect: () => void player.setSleepTimer({ kind: 'off' }),
    });
    openMenuAt(anchor, 'Sleep timer', items);
  }

  function openSleepMenu(event: MouseEvent) {
    if (menu.open?.label === 'Sleep timer') {
      menu.close();
      return;
    }
    openSleepMenuAt(anchorOf(event.currentTarget as HTMLElement | null));
  }

  async function openDeviceMenuAt(anchor: { x: number; y: number }) {
    if (!audioSettings) return;
    const build = (): MenuItem[] => {
      const list =
        audioSettings.audioDevices.length > 0
          ? [...audioSettings.audioDevices]
          : [{ name: 'auto', description: 'Autoselect device' }];
      const saved = audioSettings.audioDevice;
      if (saved && !list.some((device) => device.name === saved)) {
        list.push({ name: saved, description: saved });
      }
      return list.map((device) => ({
        label: device.description,
        Icon: device.name === (saved ?? 'auto') ? CheckIcon : undefined,
        onselect: () => void audioSettings.setAudioDevice(device.name),
      }));
    };
    const label = 'Audio output device';
    openMenuAt(anchor, label, build());
    await audioSettings.refreshDevices();
    // Refresh in place, unless the user already closed or replaced the menu.
    if (menu.open?.label === label) openMenuAt(anchor, label, build());
  }

  function openToolsMenu(event: MouseEvent) {
    if (menu.open?.label === 'Playback tools') {
      menu.close();
      return;
    }
    const anchor = anchorOf(event.currentTarget as HTMLElement | null);
    const items: MenuItem[] = [
      {
        label: sleepActive ? `${sleepLabel}` : 'Sleep timer',
        Icon: MoonIcon,
        onselect: () => openSleepMenuAt(anchor),
      },
    ];
    if (audioSettings) {
      items.push({
        label: `Audio output: ${activeDeviceName}`,
        Icon: SpeakerHifiIcon,
        onselect: () => void openDeviceMenuAt(anchor),
      });
      items.push({
        label: 'Loudness normalization',
        Icon: audioSettings.loudnessNormalization ? CheckIcon : undefined,
        separated: true,
        onselect: () =>
          void audioSettings.setLoudnessNormalization(!(audioSettings.loudnessNormalization ?? false)),
      });
    }
    openMenuAt(anchor, 'Playback tools', items);
  }
</script>

<section class="player" aria-label="Player">
  <div class="player-now">
    {#if current}
      {@const track = current.track}
      {@const artists = track.artists.join(', ')}
      {#if ontogglenowplaying}
        <button
          type="button"
          class="now-art cursor-pointer p-0 border-0 bg-transparent text-left"
          aria-label={nowPlayingOpen ? 'Close now playing view' : 'Open now playing view'}
          onclick={(event) => press(event, () => ontogglenowplaying())}
        >
          <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
        </button>
      {:else}
        <div class="now-art">
          <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
        </div>
      {/if}
      <div class="min-w-0">
        <p class="truncate font-semibold" title={track.title}>{track.title}</p>
        {#if artists}
          <p class="text-ink-faint text-meta truncate" title={artists}>{artists}</p>
        {/if}
        <div class="flex items-center gap-2">
          <p class="text-ink-soft truncate text-[12px] empty:-mr-2" role="status">
            {stageWords(status, player.state?.loadingStage) ?? WORDS[status]}
          </p>
          <SecondsLeft {status} stage={player.state?.loadingStage} />
          {#if status === 'error'}
            <button
              type="button"
              class="retry"
              onclick={(event) => press(event, () => player.togglePlay())}
            >
              Try again
            </button>
          {/if}
          {#if player.adSkipped}
            <p class="text-ink-soft truncate text-[12px]" role="status">Spotify ad skipped</p>
          {/if}
        </div>
      </div>
      <!-- A local file belongs to no service: nothing to keep or start a radio from. -->
      {#if track.sources.length > 0}
        <LikeButton
          liked={library.isLiked(track.id)}
          title={track.title}
          ontoggle={() => void library.toggle(track.id)}
        />
        {#if !track.unplayable}
          <RadioButton title={track.title} onstart={() => void player.startRadio(track.id)} />
        {/if}
      {/if}
      {#if choices.length > 1}
        <div class="flex flex-none gap-1" role="group" aria-label="Source">
          {#each choices as tag (tag.source)}
            <button
              type="button"
              class="source-pill"
              data-source={tag.source}
              aria-label="Play from {SOURCE_NAMES[tag.source]}"
              aria-pressed={tag.source === service}
              title="Play from {SOURCE_NAMES[tag.source]}"
              translate="no"
              onclick={(event) => press(event, () => player.switchSource(tag.source))}
            >
              {tag.badge}
            </button>
          {/each}
        </div>
      {:else if service}
        <span class="sr-only">From {SOURCE_NAMES[service]}</span>
        <span class="flex flex-none" aria-hidden="true">
          <SourceBadge source={service} badge={SOURCE_BADGES[service]} />
        </span>
      {/if}
    {:else}
      <div class="art-slot" aria-hidden="true">
        <MusicNoteIcon size={24} />
      </div>
      <p class="text-ink-soft min-w-0 truncate">Nothing is playing</p>
    {/if}
  </div>

  <div class="player-centre">
    <div class="flex items-center gap-2">
      <Tooltip label="Shuffle" side="top">
        <IconButton
          label="Shuffle"
          class="player-mode"
          disabled={player.state === null}
          aria-pressed={shuffle}
          onclick={() => void player.toggleShuffle()}
        >
          <ShuffleIcon size={20} aria-hidden="true" />
        </IconButton>
      </Tooltip>
      <!-- aria-disabled here and on Next, so losing one does not throw the focus away. -->
      <Tooltip label="Previous (Ctrl+Left)" side="top">
        <IconButton
          label="Previous"
          disabled={idle}
          aria-disabled={!canPrevious}
          onclick={() => void player.previous()}
        >
          <SkipBackIcon size={20} weight="fill" aria-hidden="true" />
        </IconButton>
      </Tooltip>
      <LoadingRing {status} stage={player.state?.loadingStage} entry={current?.key}>
        <Tooltip label={playing ? 'Pause (Space)' : 'Play (Space)'} side="top">
          <IconButton
            label={playing ? 'Pause' : 'Play'}
            variant="accent"
            disabled={idle}
            onclick={() => void player.togglePlay()}
          >
            {#if playing}
              <PauseIcon size={16} weight="fill" aria-hidden="true" />
            {:else}
              <PlayIcon size={16} weight="fill" aria-hidden="true" />
            {/if}
          </IconButton>
        </Tooltip>
      </LoadingRing>
      <Tooltip label="Next (Ctrl+Right)" side="top">
        <IconButton
          label="Next"
          disabled={idle}
          aria-disabled={!canNext}
          onclick={() => void player.next()}
        >
          <SkipForwardIcon size={20} weight="fill" aria-hidden="true" />
        </IconButton>
      </Tooltip>
      <Tooltip label={REPEAT_LABELS[repeat]} side="top">
        <IconButton
          label={REPEAT_LABELS[repeat]}
          class="player-mode"
          disabled={player.state === null}
          aria-pressed={repeat !== 'off'}
          onclick={() => void player.cycleRepeat()}
        >
          {#if repeat === 'one'}
            <RepeatOnceIcon size={20} aria-hidden="true" />
          {:else}
            <RepeatIcon size={20} aria-hidden="true" />
          {/if}
        </IconButton>
      </Tooltip>
    </div>
    <!-- A new track drops a half-made drag without remounting the slider. -->
    <SeekBar
      positionMs={player.positionMs}
      durationMs={player.state?.durationMs ?? 0}
      disabled={!seekable}
      resetKey={current?.key}
      onseek={(positionMs) => player.seek(positionMs)}
    />
  </div>

  <div class="player-end">
    {#if sleepActive}
      <Tooltip label={sleepLabel} side="top">
        <button
          type="button"
          class="sleep-pill"
          aria-label={sleepLabel}
          aria-haspopup="menu"
          aria-expanded={menu.open?.label === 'Sleep timer'}
          onclick={openSleepMenu}
        >
          <MoonIcon size={14} weight="fill" aria-hidden="true" />
          <span>{sleepBadge}</span>
        </button>
      </Tooltip>
    {/if}
    {#if ontogglenowplaying}
      <Tooltip label="Now playing view" side="top">
        <IconButton
          label="Now playing view"
          aria-pressed={nowPlayingOpen}
          onclick={() => ontogglenowplaying()}
        >
          {#if nowPlayingOpen}
            <ArrowsInSimpleIcon size={20} aria-hidden="true" data-icon="arrows-in" />
          {:else}
            <ArrowsOutSimpleIcon size={20} aria-hidden="true" data-icon="arrows-out" />
          {/if}
        </IconButton>
      </Tooltip>
    {/if}
    <Tooltip label="Queue" side="top">
      <IconButton
        label="Queue"
        aria-expanded={queueOpen}
        aria-controls="queue-panel"
        onclick={() => ontogglequeue()}
      >
        <QueueIcon size={20} weight={queueOpen ? 'fill' : 'regular'} aria-hidden="true" />
      </IconButton>
    </Tooltip>
    <Tooltip label="Playback tools" side="top">
      <IconButton
        label="Playback tools"
        aria-haspopup="menu"
        aria-expanded={menu.open?.label === 'Playback tools'}
        onclick={openToolsMenu}
      >
        <SlidersHorizontalIcon size={20} aria-hidden="true" />
      </IconButton>
    </Tooltip>
    <span class="player-divider" aria-hidden="true"></span>
    <VolumeSlider
      volume={player.state?.volume ?? 0}
      disabled={player.state === null}
      onvolume={(volume) => player.setVolume(volume)}
    />
  </div>
</section>

{#if menu.open}
  <ContextMenu {...menu.open} onclose={() => menu.close()} />
{/if}
