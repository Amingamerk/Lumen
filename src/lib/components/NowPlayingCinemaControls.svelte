<!--
  Integrated playback controls for F11 fullscreen Now Playing: sits quietly beneath
  the track title and artist so the blurred artwork fills the whole screen with no
  bottom bar.
-->
<script lang="ts">
  import PauseIcon from 'phosphor-svelte/lib/PauseIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import RepeatIcon from 'phosphor-svelte/lib/RepeatIcon';
  import RepeatOnceIcon from 'phosphor-svelte/lib/RepeatOnceIcon';
  import ShuffleIcon from 'phosphor-svelte/lib/ShuffleIcon';
  import SkipBackIcon from 'phosphor-svelte/lib/SkipBackIcon';
  import SkipForwardIcon from 'phosphor-svelte/lib/SkipForwardIcon';
  import { releasePointerFocus } from '../focus';
  import type { RepeatMode } from '../ipc';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import LikeButton from './LikeButton.svelte';
  import SeekBar from './SeekBar.svelte';
  import IconButton from './ui/IconButton.svelte';
  import LoadingRing from './ui/LoadingRing.svelte';
  import SecondsLeft from './ui/SecondsLeft.svelte';
  import Tooltip from './ui/Tooltip.svelte';
  import VolumeSlider from './VolumeSlider.svelte';

  interface Props {
    player: PlayerStore;
    library: LibraryStore;
  }

  let { player, library }: Props = $props();

  const REPEAT_LABELS: Record<RepeatMode, string> = {
    off: 'Repeat',
    all: 'Repeat all',
    one: 'Repeat one',
  };

  const current = $derived(player.state?.current ?? null);
  const idle = $derived(current === null);
  const status = $derived(player.state?.status ?? 'idle');
  const waiting = $derived(status === 'loading' || status === 'reconnecting');
  const playing = $derived(status === 'playing' || waiting);
  const seekable = $derived(!idle && !waiting && status !== 'error');
  const canNext = $derived(player.state?.canNext ?? false);
  const canPrevious = $derived(player.state?.canPrevious ?? false);
  const shuffle = $derived(player.state?.shuffle ?? false);
  const repeat = $derived(player.state?.repeat ?? 'off');

  function press(event: MouseEvent, action: () => unknown) {
    releasePointerFocus(event);
    void action();
  }
</script>

<div class="cinema-controls" aria-label="Playback controls">
  <SeekBar
    positionMs={player.positionMs}
    durationMs={player.state?.durationMs ?? 0}
    disabled={!seekable}
    resetKey={current?.key}
    onseek={(ms) => player.seek(ms)}
  />

  <div class="cinema-transport">
    <div class="cinema-side cinema-side-left">
      {#if current}
        <LikeButton
          liked={library.isLiked(current.track.id)}
          title={current.track.title}
          ontoggle={() => void library.toggle(current.track.id)}
        />
      {/if}
    </div>

    <div class="cinema-center">
      <Tooltip label={shuffle ? 'Shuffle on' : 'Shuffle'} side="top">
        <IconButton
          label={shuffle ? 'Shuffle on' : 'Shuffle'}
          class="player-mode"
          aria-pressed={shuffle}
          onclick={(e) => press(e, () => player.toggleShuffle())}
        >
          <ShuffleIcon size={18} aria-hidden="true" />
        </IconButton>
      </Tooltip>

      <Tooltip label="Previous" side="top">
        <IconButton
          label="Previous"
          disabled={!canPrevious}
          onclick={(e) => press(e, () => player.previous())}
        >
          <SkipBackIcon size={20} weight="fill" aria-hidden="true" />
        </IconButton>
      </Tooltip>

      <!-- No words here, so the seconds hang under the button. -->
      <span class="relative flex">
        <LoadingRing {status} stage={player.state?.loadingStage} entry={current?.key}>
          <Tooltip label={playing ? 'Pause' : 'Play'} side="top">
            <IconButton
              label={playing ? 'Pause' : 'Play'}
              variant="accent"
              disabled={idle}
              onclick={(e) => press(e, () => player.togglePlay())}
            >
              {#if playing}
                <PauseIcon size={20} weight="fill" aria-hidden="true" />
              {:else}
                <PlayIcon size={20} weight="fill" aria-hidden="true" />
              {/if}
            </IconButton>
          </Tooltip>
        </LoadingRing>
        <SecondsLeft
          {status}
          stage={player.state?.loadingStage}
          class="absolute top-full left-1/2 -translate-x-1/2 whitespace-nowrap"
        />
      </span>

      <Tooltip label="Next" side="top">
        <IconButton
          label="Next"
          disabled={!canNext}
          onclick={(e) => press(e, () => player.next())}
        >
          <SkipForwardIcon size={20} weight="fill" aria-hidden="true" />
        </IconButton>
      </Tooltip>

      <Tooltip label={REPEAT_LABELS[repeat]} side="top">
        <IconButton
          label={REPEAT_LABELS[repeat]}
          class="player-mode"
          aria-pressed={repeat !== 'off'}
          onclick={(e) => press(e, () => player.cycleRepeat())}
        >
          {#if repeat === 'one'}
            <RepeatOnceIcon size={18} aria-hidden="true" />
          {:else}
            <RepeatIcon size={18} aria-hidden="true" />
          {/if}
        </IconButton>
      </Tooltip>
    </div>

    <div class="cinema-side cinema-side-right">
      <VolumeSlider
        volume={player.state?.volume ?? 100}
        disabled={player.state === null}
        onvolume={(v) => player.setVolume(v)}
      />
    </div>
  </div>
</div>

<style>
  .cinema-controls {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: min(100%, 480px);
    margin-top: 24px;
  }

  .cinema-transport {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 12px;
  }

  .cinema-center {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
  }

  .cinema-side {
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .cinema-side-left {
    justify-content: flex-start;
  }

  .cinema-side-right {
    justify-content: flex-end;
  }

  .cinema-side-right :global(.volume) {
    max-width: 112px;
  }
</style>
