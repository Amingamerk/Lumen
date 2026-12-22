<!--
  The mini player: the whole window while Rust has shrunk it into a small player
  that stays on top. It shows what Rust says and asks Rust for changes, like the
  player bar. A press on its background moves the window, which has no title bar.
-->
<script lang="ts">
  import ArrowsOutIcon from 'phosphor-svelte/lib/ArrowsOutIcon';
  import MusicNoteIcon from 'phosphor-svelte/lib/MusicNoteIcon';
  import PauseIcon from 'phosphor-svelte/lib/PauseIcon';
  import PlayIcon from 'phosphor-svelte/lib/PlayIcon';
  import SkipBackIcon from 'phosphor-svelte/lib/SkipBackIcon';
  import SkipForwardIcon from 'phosphor-svelte/lib/SkipForwardIcon';
  import { stageWords } from '../loading';
  import type { PlaybackStatus } from '../ipc';
  import type { MiniPlayerStore } from '../stores/miniPlayer.svelte';
  import type { PlayerStore } from '../stores/player.svelte';
  import CoverArt from './CoverArt.svelte';
  import SeekBar from './SeekBar.svelte';
  import IconButton from './ui/IconButton.svelte';
  import LoadingRing from './ui/LoadingRing.svelte';
  import SecondsLeft from './ui/SecondsLeft.svelte';

  interface Props {
    player: PlayerStore;
    mini: MiniPlayerStore;
  }

  let { player, mini }: Props = $props();

  /** The statuses the controls alone do not tell apart, as the player bar says them. */
  const WORDS: Partial<Record<PlaybackStatus, string>> = {
    loading: 'Loading…',
    reconnecting: 'Reconnecting…',
    error: 'Could not play',
  };

  const current = $derived(player.state?.current ?? null);
  const idle = $derived(current === null);
  const status = $derived(player.state?.status ?? 'idle');
  const waiting = $derived(status === 'loading' || status === 'reconnecting');
  // While it waits it is about to play, so the button pauses.
  const playing = $derived(status === 'playing' || waiting);
  const seekable = $derived(!idle && !waiting && status !== 'error');
  const canNext = $derived(player.state?.canNext ?? false);
  const canPrevious = $derived(player.state?.canPrevious ?? false);

  /** A left press on the background, not on a control, moves the window. */
  function onpointerdown(event: PointerEvent) {
    if (event.button !== 0) return;
    if (event.target instanceof Element && event.target.closest('button, input')) return;
    event.preventDefault();
    void mini.drag();
  }
</script>

<section class="mini" aria-label="Mini player" {onpointerdown}>
  <div class="mini-art">
    {#if current}
      {@const track = current.track}
      <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
    {:else}
      <div class="mini-slot" aria-hidden="true">
        <MusicNoteIcon size={24} />
      </div>
    {/if}
  </div>

  <div class="mini-text">
    {#if current}
      {@const track = current.track}
      {@const artists = track.artists.join(', ')}
      <p class="truncate font-semibold" title={track.title}>{track.title}</p>
      <div class="flex items-baseline gap-1.5">
        <p class="text-ink-faint min-w-0 truncate text-[12px]" title={artists} role="status">
          {mini.error ?? stageWords(status, player.state?.loadingStage) ?? WORDS[status] ?? artists}
        </p>
        {#if !mini.error}
          <SecondsLeft {status} stage={player.state?.loadingStage} />
        {/if}
      </div>
    {:else}
      <p class="text-ink-soft truncate">Nothing is playing</p>
      {#if mini.error}
        <p class="text-ink-faint truncate text-[12px]" title={mini.error} role="status">
          {mini.error}
        </p>
      {/if}
    {/if}
  </div>

  <div class="mini-controls">
    <IconButton
      label="Previous"
      size="sm"
      disabled={idle}
      aria-disabled={!canPrevious}
      onclick={() => void player.previous()}
    >
      <SkipBackIcon size={18} weight="fill" aria-hidden="true" />
    </IconButton>
    <LoadingRing {status} stage={player.state?.loadingStage} entry={current?.key}>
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
    </LoadingRing>
    <IconButton
      label="Next"
      size="sm"
      disabled={idle}
      aria-disabled={!canNext}
      onclick={() => void player.next()}
    >
      <SkipForwardIcon size={18} weight="fill" aria-hidden="true" />
    </IconButton>
  </div>

  <div class="mini-leave">
    <IconButton label="Full window" size="sm" title="Full window" onclick={() => void mini.leave()}>
      <ArrowsOutIcon size={16} aria-hidden="true" />
    </IconButton>
  </div>

  <div class="mini-seek">
    <!-- A new track drops a half-made drag without remounting the slider. -->
    <SeekBar
      positionMs={player.positionMs}
      durationMs={player.state?.durationMs ?? 0}
      disabled={!seekable}
      resetKey={current?.key}
      onseek={(positionMs) => player.seek(positionMs)}
    />
  </div>
</section>

<style>
  .mini {
    display: grid;
    grid-template:
      'art text controls leave' 64px
      'seek seek seek seek' auto
      / 64px minmax(0, 1fr) auto auto;
    align-items: center;
    column-gap: 10px;
    row-gap: 4px;
    height: 100vh;
    padding: 10px 12px 6px;
    overflow: hidden;
    background: var(--color-deck);
    border: 1px solid var(--color-edge);
    user-select: none;
  }

  .mini-art {
    grid-area: art;
    width: 64px;
    height: 64px;
  }

  .mini-art :global(.art) {
    align-items: center;
    justify-content: center;
    padding: 0;
  }

  .mini-slot {
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    border-radius: var(--radius-card);
    background: var(--color-raise);
    color: var(--color-ink-faint);
  }

  .mini-text {
    grid-area: text;
    min-width: 0;
  }

  .mini-controls {
    grid-area: controls;
    display: flex;
    align-items: center;
    gap: 2px;
  }

  /* Room for the ring, clear of the buttons beside it. */
  .mini-controls :global(.loading-ring) {
    margin-inline: 4px;
  }

  .mini-leave {
    grid-area: leave;
    align-self: start;
  }

  .mini-seek {
    grid-area: seek;
  }

  /* A notice sits over the small window's foot, not above a player bar it has no room for. */
  :global(body:has(.mini) .toast) {
    bottom: 8px;
    max-width: calc(100vw - 16px);
  }

  .mini :global(.icon-btn:is(:disabled, [aria-disabled='true']):hover) {
    color: var(--color-ink-soft);
  }

  .mini :global(.icon-btn-accent:is(:disabled, :disabled:hover)) {
    background: var(--color-lume);
    color: var(--color-night);
  }
</style>
