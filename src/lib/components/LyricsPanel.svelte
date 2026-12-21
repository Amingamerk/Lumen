<!--
  Synced and plain lyrics panel for NowPlayingView. Highlights the active line
  from player.positionMs (zero polling), auto-scrolls smoothly while respecting
  prefers-reduced-motion, and seeks when a synced line is clicked.
-->
<script module lang="ts">
  import type { TrackLyrics } from '../ipc';

  /** Lyrics a parent fetched once, so the panel does not ask again. */
  export interface LyricsState {
    loading: boolean;
    error: string | null;
    lyrics: TrackLyrics | null;
    /** Asks again after an error. */
    retry?: () => void;
  }
</script>

<script lang="ts">
  import MusicNotesSimpleIcon from 'phosphor-svelte/lib/MusicNotesSimpleIcon';
  import TextAlignLeftIcon from 'phosphor-svelte/lib/TextAlignLeftIcon';
  import { untrack } from 'svelte';
  import { describeError } from '../errors';
  import { releasePointerFocus } from '../focus';
  import type { LyricLine } from '../ipc';
  import type { PlayerStore } from '../stores/player.svelte';

  interface Props {
    player: PlayerStore;
    trackId: string | null;
    /** What the parent already fetched. Without it the panel fetches for itself. */
    preloaded?: LyricsState;
  }

  let { player, trackId, preloaded }: Props = $props();

  let ownLoading = $state(false);
  let ownError = $state<string | null>(null);
  let ownLyrics = $state.raw<TrackLyrics | null>(null);
  const loading = $derived(preloaded ? preloaded.loading : ownLoading);
  const error = $derived(preloaded ? preloaded.error : ownError);
  const lyrics = $derived(preloaded ? preloaded.lyrics : ownLyrics);
  let containerEl = $state<HTMLElement>();
  let requestSeq = 0;
  /** True after the user scrolls by hand: the panel stops following playback. */
  let followPaused = $state(false);

  function pauseFollow() {
    followPaused = true;
  }

  async function load(id: string) {
    const seq = ++requestSeq;
    ownLoading = true;
    ownError = null;
    ownLyrics = null;
    try {
      const result = await player.getLyrics(id);
      if (seq !== requestSeq) return;
      ownLyrics = result;
    } catch (err) {
      if (seq !== requestSeq) return;
      ownError = describeError(err);
    } finally {
      if (seq === requestSeq) ownLoading = false;
    }
  }

  $effect(() => {
    const id = trackId;
    followPaused = false;
    if (preloaded) return;
    if (!id) {
      requestSeq += 1;
      ownLoading = false;
      ownError = null;
      ownLyrics = null;
      return;
    }
    untrack(() => void load(id));
  });

  function findActiveLine(lines: LyricLine[], positionMs: number): number {
    if (lines.length === 0 || positionMs < lines[0].timeMs) return -1;
    let lo = 0;
    let hi = lines.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lines[mid].timeMs <= positionMs) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  const activeIndex = $derived(
    lyrics?.status === 'synced' ? findActiveLine(lyrics.synced, player.positionMs) : -1,
  );

  $effect(() => {
    const index = activeIndex;
    if (index < 0 || !containerEl || followPaused) return;
    const target = containerEl.querySelector<HTMLElement>(`[data-lyric-index="${index}"]`);
    if (!target || typeof target.scrollIntoView !== 'function') return;
    const reduced =
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    target.scrollIntoView({
      block: 'center',
      behavior: reduced ? 'auto' : 'smooth',
    });
  });
</script>

<div
  bind:this={containerEl}
  class="lyrics-panel"
  role="presentation"
  onwheel={pauseFollow}
  ontouchmove={pauseFollow}
>
  {#if !trackId}
    <div class="lyrics-state">
      <p class="text-ink-faint">Nothing playing</p>
    </div>
  {:else if loading}
    <div class="lyrics-loading" role="status" aria-label="Loading lyrics…">
      <span class="track-blank"></span>
      <span class="track-blank"></span>
      <span class="track-blank"></span>
    </div>
  {:else if error}
    <div class="lyrics-state">
      <p class="text-ink-soft" role="alert">{error}</p>
      <button
        type="button"
        class="btn btn-secondary btn-md mt-3"
        onclick={(event) => {
          releasePointerFocus(event);
          if (preloaded) preloaded.retry?.();
          else if (trackId) void load(trackId);
        }}
      >
        Try again
      </button>
    </div>
  {:else if lyrics?.status === 'synced'}
    <ol class="lyrics-synced" aria-label="Synced lyrics">
      {#each lyrics.synced as line, index (`${line.timeMs}-${index}`)}
        {@const active = index === activeIndex}
        {@const past = activeIndex >= 0 && index < activeIndex}
        <li>
          <button
            type="button"
            class="lyric-line"
            data-lyric-index={index}
            data-active={active ? '' : undefined}
            data-past={past ? '' : undefined}
            aria-current={active ? 'true' : undefined}
            onclick={(event) => {
              releasePointerFocus(event);
              void player.seek(line.timeMs);
            }}
          >
            {line.text}
          </button>
        </li>
      {/each}
    </ol>
    {#if lyrics.source}
      <p class="lyrics-credit">Lyrics via {lyrics.source}</p>
    {/if}
  {:else if lyrics?.status === 'plain' && lyrics.plain}
    <p class="lyrics-note">Unsynced lyrics</p>
    <p class="lyrics-plain">{lyrics.plain}</p>
    {#if lyrics.source}
      <p class="lyrics-credit">Lyrics via {lyrics.source}</p>
    {/if}
  {:else if lyrics?.status === 'instrumental'}
    <div class="lyrics-state">
      <MusicNotesSimpleIcon size={28} class="text-ink-faint mb-2" aria-hidden="true" />
      <p class="font-semibold">Instrumental track</p>
      <p class="text-ink-faint mt-1 text-sm">This song has no vocals.</p>
    </div>
  {:else}
    <div class="lyrics-state">
      <TextAlignLeftIcon size={28} class="text-ink-faint mb-2" aria-hidden="true" />
      <p class="font-semibold">No lyrics found</p>
    </div>
  {/if}
  {#if followPaused && lyrics?.status === 'synced' && activeIndex >= 0}
    <button
      type="button"
      class="lyrics-jump"
      onclick={(event) => {
        releasePointerFocus(event);
        followPaused = false;
      }}
    >
      Jump to current line
    </button>
  {/if}
</div>

<style>
  .lyrics-jump {
    position: sticky;
    bottom: 12px;
    align-self: center;
    padding: 6px 14px;
    border: 1px solid var(--color-edge);
    border-radius: 999px;
    background: var(--color-raise);
    color: var(--color-ink);
    font-size: var(--text-meta);
    font-weight: 600;
    cursor: pointer;
  }

  .lyrics-panel {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .lyrics-loading {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 32px 16px;
  }

  .lyrics-loading .track-blank:nth-child(2) {
    width: 64%;
  }

  .lyrics-loading .track-blank:nth-child(3) {
    width: 48%;
  }

  .lyrics-state {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 32px 16px;
    text-align: center;
  }

  .lyrics-synced {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 4px 28px;
  }

  .lyric-line {
    display: block;
    width: 100%;
    padding: 10px 14px;
    border-left: 3px solid transparent;
    border-radius: var(--radius-row);
    color: var(--color-ink-soft);
    font-family: var(--font-display);
    font-size: 1.2rem;
    font-weight: 600;
    line-height: 1.4;
    text-align: left;
    cursor: pointer;
  }

  .lyric-line:hover {
    background: var(--color-raise);
    color: var(--color-ink);
  }

  .lyric-line[data-past] {
    color: var(--color-ink-faint);
  }

  .lyric-line[data-active] {
    border-left-color: var(--color-lume);
    background: var(--color-raise);
    color: var(--color-ink);
    font-weight: 700;
    opacity: 1;
  }

  .lyrics-note {
    margin-bottom: 12px;
    color: var(--color-ink-faint);
    font-size: var(--text-meta);
  }

  .lyrics-plain {
    max-width: 62ch;
    color: var(--color-ink-soft);
    font-size: 1rem;
    line-height: 1.75;
    white-space: pre-line;
  }

  .lyrics-credit {
    margin-top: 20px;
    padding-top: 12px;
    border-top: 1px solid var(--color-edge);
    color: var(--color-ink-faint);
    font-size: var(--text-table);
  }

  @media (prefers-reduced-motion: no-preference) {
    .lyric-line {
      transition:
        background-color var(--duration-hover) var(--ease-glide),
        border-color var(--duration-hover) var(--ease-glide),
        color var(--duration-hover) var(--ease-glide),
        opacity var(--duration-hover) var(--ease-glide);
    }
  }
</style>
