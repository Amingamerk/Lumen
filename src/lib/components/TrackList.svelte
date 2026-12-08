<!-- Songs as rows, drawn a window at a time. A click anywhere on a row plays it. -->
<script lang="ts">
  import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
  import { releasePointerFocus } from '../focus';
  import { formatDuration, UNPLAYABLE } from '../format';
  import type { QueuePlacement, TrackRow } from '../ipc';
  import { useRadio } from '../radio';
  import { spotifyOnly } from '../sources';
  import { usePlayback } from '../playback';
  import CoverArt from './CoverArt.svelte';
  import UnmatchedLabel from './UnmatchedLabel.svelte';
  import LikeButton from './LikeButton.svelte';
  import QueueButtons from './QueueButtons.svelte';
  import RadioButton from './RadioButton.svelte';
  import SourceBadge from './SourceBadge.svelte';
  import TrackTitle from './ui/TrackTitle.svelte';
  import VirtualRows from './VirtualRows.svelte';
  import { MenuState } from './ui/menu.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import { buildTrackMenuItems } from '../trackMenu';

  interface Props {
    tracks: TrackRow[];
    /** The id of the heading that names the list. */
    labelledby: string;
    onplay: (trackId: string) => void;
    /** Whether a song is liked. Without it, rows have no heart. */
    liked?: (trackId: string) => boolean;
    onlike?: (trackId: string) => void;
    /** Without it, rows have no button for adding to a playlist. */
    onadd?: (track: TrackRow) => void;
    /** Without it, rows have no buttons for the queue. */
    onqueue?: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Cover and title line only, for a small space such as the Top Result card. */
    compact?: boolean;
  }

  let { tracks, labelledby, onplay, liked, onlike, onadd, onqueue, compact = false }: Props = $props();
  const connected = usePlayback();

  const radio = useRadio();
  const listMenu = new MenuState();
</script>

<VirtualRows
  items={tracks}
  rowHeight={64}
  {labelledby}
  key={(track) => track.id}
  class={compact ? 'tracks tracks-compact' : 'tracks'}
  rowClass="track"
>
  {#snippet row(track)}
    {@const artists = track.artists.join(', ')}
    <!-- A song with no match plays only on the Spotify playback account. -->
    {@const waiting = track.unmatched === true && !connected()}
    {@const off = waiting || !!track.unplayable}
    <div
      class="contents"
      {...listMenu.handler(track.title, () => buildTrackMenuItems({
        track,
        playable: !off,
        connected: connected(),
        onqueue: onqueue ? (placement) => onqueue(track.id, placement, track.title) : undefined,
        onadd: onadd ? () => onadd(track) : undefined,
        radio: radio && !off && !spotifyOnly(track) ? radio : undefined,
        isLiked: liked ? liked(track.id) : undefined,
        onlike: onlike ? () => onlike(track.id) : undefined,
        onplay: () => onplay(track.id),
      }))}
    >
      <!-- Tracks of one album share its cover. -->
      <div class="size-10">
        <CoverArt title={track.album ?? track.title} trackId={track.hasArt ? track.id : null} />
      </div>
      <div class="min-w-0" data-unmatched={waiting || undefined} data-unplayable={track.unplayable}>
        <TrackTitle title={track.title}>
          {#if waiting}<UnmatchedLabel /> ·
          {:else if track.unplayable}<span class="font-semibold">{UNPLAYABLE[track.unplayable]}</span> ·
          {/if}{[artists, track.album, track.durationMs > 0 ? formatDuration(track.durationMs) : ''].filter(Boolean).join(' · ')}
        </TrackTitle>
      </div>
      <div class="track-sources flex justify-end gap-1">
        {#each track.sources as tag (tag.source)}
          <SourceBadge source={tag.source} badge={tag.badge} />
        {/each}
      </div>
      <div class="track-end">
        {#if liked && onlike && !track.unplayable}
          <LikeButton liked={liked(track.id)} title={track.title} ontoggle={() => onlike(track.id)} />
        {/if}
        {#if onqueue && !off}
          <QueueButtons title={track.title} onqueue={(placement) => onqueue(track.id, placement, track.title)} />
        {/if}
        {#if radio && !off && !spotifyOnly(track)}
          <RadioButton title={track.title} onstart={() => radio(track.id)} />
        {/if}
        {#if onadd && !track.unplayable}
          <button
            type="button"
            class="row-action"
            aria-label="Add {track.title} to a playlist"
            onclick={(event) => {
              releasePointerFocus(event);
              onadd(track);
            }}
          >
            <PlusIcon size={18} aria-hidden="true" />
          </button>
        {/if}
      </div>
      {#if !off}
        <!-- Lies over the whole row. -->
        <button
          type="button"
          class="row-play"
          aria-label="Play {track.title} by {artists}"
          onclick={(event) => {
            releasePointerFocus(event);
            onplay(track.id);
          }}
        ></button>
      {/if}
    </div>
  {/snippet}
</VirtualRows>
{#if listMenu.open}
  <ContextMenu {...listMenu.open} onclose={() => listMenu.close()} />
{/if}
