<!--
  The "Review matches" part of the Library: the doubtful matches, then the songs
  nothing matched, a window of them at a time.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import ListChecksIcon from 'phosphor-svelte/lib/ListChecksIcon';
  import { releasePointerFocus } from '../focus';
  import { countLabel, formatDuration } from '../format';
  import type { ReviewRow } from '../ipc';
  import { usePlayback } from '../playback';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import EmptyState from './EmptyState.svelte';
  import ReplaceDialog from './ReplaceDialog.svelte';
  import VirtualRows from './VirtualRows.svelte';

  interface Props {
    spotify: SpotifyStore;
  }

  let { spotify }: Props = $props();

  // The song's two lines, with its actions under them.
  const ROW_HEIGHT = 112;

  const connected = usePlayback();

  const rows = $derived(spotify.reviews());
  const total = $derived(rows.total);
  const positions = $derived(Array.from({ length: total ?? 0 }, (_, position) => position));

  // Matching announces every song it settles, and every correction.
  const revision = $derived(spotify.matching?.revision ?? 0);
  let shown: number | null = null;
  // Rows do not move under the pointer: a change waits until it has left. What
  // the user does here shows at once.
  let pointed = false;
  let outdated = false;

  function reload() {
    outdated = false;
    rows.refresh();
  }

  function release() {
    pointed = false;
    if (outdated) reload();
  }

  $effect(() => {
    const now = revision;
    untrack(() => {
      if (shown !== null && now !== shown) {
        // With nothing listed there is nothing to hold still.
        if (pointed && rows.total !== 0) outdated = true;
        else reload();
      }
      shown = now;
    });
  });

  // Not after a refusal: a list that loads clears the reason being shown.
  async function accept(trackId: string, video: string) {
    if (await spotify.acceptMatch(trackId, video)) reload();
  }

  async function keepSpotify(trackId: string) {
    if (await spotify.keepSpotifyMatch(trackId)) reload();
  }

  async function replace(trackId: string, video: string) {
    await spotify.replaceMatch(trackId, video);
    reload();
  }

  // The first page also says how long the list is.
  $effect(() => {
    const list = rows;
    untrack(() => list.show(0, 0));
    return () => list.stop();
  });

  let replacing = $state.raw<ReviewRow | null>(null);

  const length = (ms: number) => (ms > 0 ? formatDuration(ms) : '');

  /** How the candidate's length compares, in whole seconds. */
  function difference({ track, candidate }: ReviewRow): string {
    if (!candidate?.durationMs || !track.durationMs) return '';
    const seconds = Math.round((candidate.durationMs - track.durationMs) / 1000);
    if (seconds === 0) return '';
    return `${Math.abs(seconds)} s ${seconds > 0 ? 'longer' : 'shorter'}`;
  }

  const joined = (...parts: string[]) => parts.filter(Boolean).join(' · ');

  /** What follows the candidate's title. */
  function about(item: ReviewRow): string {
    const { candidate } = item;
    if (!candidate) return '';
    const artists = candidate.artists.join(', ');
    const where = candidate.source === 'soundcloud' ? 'on SoundCloud' : '';
    const parts = joined(artists, length(candidate.durationMs), difference(item), where);
    return parts && `· ${parts}`;
  }

  function act(event: MouseEvent, action: () => void) {
    releasePointerFocus(event);
    action();
  }
</script>

{#if spotify.error}
  <p class="account-note mt-6" role="alert">That did not work. Details: {spotify.error}</p>
{/if}

{#if total === 0}
  <EmptyState Icon={ListChecksIcon} title="Nothing to review">
    Imported songs show up here when their match is doubtful, or when nothing matched them.
  </EmptyState>
{:else if total !== null}
  <section class="mt-6" aria-labelledby="library-review">
    <h2 id="library-review" class="shelf-title mb-2">
      Review matches <span class="text-ink-faint text-[15px] font-normal">
        {countLabel(total, 'song', 'songs')}
      </span>
    </h2>
    <div
      role="group"
      aria-labelledby="library-review"
      onpointerenter={() => (pointed = true)}
      onpointerleave={release}
    >
      <VirtualRows
        items={positions}
        rowHeight={ROW_HEIGHT}
        labelledby="library-review"
        key={String}
        rowClass="review-row"
        onrange={(start, end) => rows.show(start, end)}
      >
        {#snippet row(position)}
          {@const item = rows.row(position)}
          {#if item}
            {@const { track, candidate } = item}
            <div class="min-w-0" class:text-ink-faint={!candidate}>
              <p class="truncate text-[15px] font-semibold">
                {track.title}
                <span class="text-ink-faint text-[13px] font-normal">
                  {joined(track.artists.join(', '), length(track.durationMs))}
                </span>
              </p>
              <p class="text-ink-soft truncate text-[13px]">
                {#if candidate}
                  Matched to
                  <span class="text-ink">{candidate.title || 'a YouTube Music song'}</span>
                  {about(item)}
                {:else}
                  No match found
                {/if}
              </p>
            </div>
            <div class="flex flex-wrap gap-2">
              {#if candidate}
                <button
                  type="button"
                  class="chip"
                  aria-label="Play the match for {track.title}"
                  onclick={(event) => act(event, () => void spotify.playMatch(track.id, candidate.video))}
                >
                  Play match
                </button>
              {/if}
              {#if connected()}
                <button
                  type="button"
                  class="chip"
                  aria-label="Play {track.title} on Spotify"
                  onclick={(event) => act(event, () => void spotify.playSpotifyMatch(track.id))}
                >
                  Play Spotify
                </button>
              {/if}
              {#if candidate}
                <button
                  type="button"
                  class="chip"
                  aria-label="Accept the match for {track.title}"
                  onclick={(event) => act(event, () => void accept(track.id, candidate.video))}
                >
                  Accept
                </button>
              {/if}
              <button
                type="button"
                class="chip"
                aria-label={candidate
                  ? `Replace the match for ${track.title}`
                  : `Find a song for ${track.title}`}
                onclick={(event) => act(event, () => (replacing = item))}
              >
                {candidate ? 'Replace' : 'Find a song'}
              </button>
              <button
                type="button"
                class="chip"
                aria-label="Keep the Spotify version for {track.title}"
                onclick={(event) => act(event, () => void keepSpotify(track.id))}
              >
                Keep Spotify
              </button>
            </div>
          {:else}
            <span class="sr-only">Loading…</span>
          {/if}
        {/snippet}
      </VirtualRows>
    </div>
  </section>
{/if}

{#if replacing}
  {@const { id, title, artists } = replacing.track}
  <ReplaceDialog
    {title}
    query={[title, ...artists].join(' ')}
    onsearch={(query) => spotify.searchReplacements(query)}
    onuse={(video) => replace(id, video)}
    onclose={() => (replacing = null)}
  />
{/if}
