<!--
  A Collection's Tracks, however many there are: only the rows near the view are in
  the DOM. It scrolls with the page, in the nearest `[data-scroller]`.
-->
<script lang="ts">
  import type { Attachment } from 'svelte/attachments';
  import PlusIcon from '../icons/PlusIcon.svelte';
  import XIcon from '../icons/XIcon.svelte';
  import { releasePointerFocus } from '../focus';
  import { formatDate, formatDuration, formatNumber, UNPLAYABLE } from '../format';
  import type { QueuePlacement, SourceKind, TrackRow } from '../ipc';
  import { useNowPlaying } from '../nowPlaying';
  import { usePlayback } from '../playback';
  import { useRadio } from '../radio';
  import { playableSources, SOURCE_NAMES } from '../sources';
  import type { TrackList } from '../stores/trackWindow.svelte';
  import { positionsIn } from '../virtual';
  import { virtualScroll } from '../virtualScroll.svelte';
  import CoverArt from './CoverArt.svelte';
  import ChromeIcon from './ui/ChromeIcon.svelte';
  import LikeButton from './LikeButton.svelte';
  import QueueButtons from './QueueButtons.svelte';
  import RadioButton from './RadioButton.svelte';
  import UnmatchedLabel from './UnmatchedLabel.svelte';
  import SourceBadge from './SourceBadge.svelte';
  import RowActions from './ui/RowActions.svelte';
  import TrackIndex from './ui/TrackIndex.svelte';
  import TrackTitle from './ui/TrackTitle.svelte';
  import { MenuState } from './ui/menu.svelte';
  import ContextMenu from './ui/ContextMenu.svelte';
  import { buildTrackMenuItems } from '../trackMenu';

  interface Props {
    tracks: TrackList;
    /**
     * A slim list for a few songs: no column names, album, date or source, and
     * every row drawn.
     */
    compact?: boolean;
    /**
     * Whether the rows are what a filter left: a row's place in the whole list is
     * then known only once the row is, and it has no number before that.
     */
    filtered?: boolean;
    /** Whether a row's menu offers "Play on" each source. Off where `onplay` ignores the source. */
    bySource?: boolean;
    /** The id of the heading that names the list. */
    labelledby: string;
    /**
     * Called with a row's position in the whole list, counted from 0, the source
     * whose badge was pressed, if one was, and the row.
     */
    onplay: (position: number, source: SourceKind | undefined, track: TrackRow) => void;
    /** Whether a song is liked. Without it, rows have no heart. */
    liked?: (trackId: string) => boolean;
    onlike?: (trackId: string) => void;
    /** Without it, rows have no button for adding to a playlist. */
    onadd?: (track: TrackRow) => void;
    /** Without it, rows have no buttons for the queue. */
    onqueue?: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Called with a row's position and song. Without it, rows have no remove button. */
    onremove?: (position: number, track: TrackRow) => void;
    /**
     * Called with a row's position and song, and the place it should move to.
     * Without it, the row menu has no "Move up" and "Move down".
     */
    onmove?: (position: number, track: TrackRow, to: number) => void;
  }

  let { tracks, labelledby, compact = false, filtered = false, bySource = true, onplay, liked, onlike, onadd, onqueue, onremove, onmove }: Props = $props();

  const connected = usePlayback();
  const radio = useRadio();
  const nowPlaying = useNowPlaying();
  const now = $derived(nowPlaying());
  const rowMenu = new MenuState();

  /** How wide the last column is: the most buttons a row can have, and the length. */
  const endWidth = $derived(
    56 +
      30 *
        ((liked && onlike ? 1 : 0) +
          (onqueue ? 2 : 0) +
          (radio ? 1 : 0) +
          (onadd ? 1 : 0) +
          (onremove ? 1 : 0)),
  );

  const ROW_HEIGHT = 56;
  const OVERSCAN = 8;

  /** Whether the column names have reached the top, with rows passing under them. */
  let stuck = $state.raw(false);
  let head = $state<HTMLElement>();

  const total = $derived(tracks.total ?? 0);
  const virtual = virtualScroll({
    get total() {
      return total;
    },
    rowHeight: ROW_HEIGHT,
    overscan: OVERSCAN,
  });
  const range = $derived(compact ? { start: 0, end: total } : virtual.range);
  const positions = $derived(positionsIn(range));

  // The "Date added" column appears once a row says when it was added, and resets when the list changes.
  let datesSeen = $state.raw(false);
  let seenFor: TrackList | undefined;
  $effect(() => {
    if (tracks !== seenFor) {
      seenFor = tracks;
      datesSeen = false;
    }
    if (!datesSeen && positions.some((at) => tracks.row(at)?.addedAt !== undefined)) {
      datesSeen = true;
    }
  });
  const showDate = $derived(datesSeen && !compact);

  // A window that is no longer shown stops asking for pages that failed.
  $effect(() => {
    const shown = tracks;
    return () => shown.stop();
  });
  $effect(() => tracks.show(range.start, range.end));

  /** Follows how much of the list is in view. */
  const follow: Attachment<HTMLElement> = (list) => {
    // A compact list draws every row and has no column names to stick.
    if (compact) return;
    const scroller = list.closest<HTMLElement>('[data-scroller]');
    if (!scroller) return;

    let stickyTop = 0;
    return virtual.follow(scroller, () => list, {
      resized: () => {
        stickyTop = head ? parseFloat(getComputedStyle(head).top) || 0 : 0;
      },
      // The column names stick below the top bar, as far down as their `top` says.
      measured: () => {
        const { top } = scroller.getBoundingClientRect();
        stuck = head !== undefined && head.getBoundingClientRect().top - top < stickyTop + 1;
      },
    });
  };
</script>

<div
  class="track-table"
  role="table"
  aria-labelledby={labelledby}
  aria-rowcount={tracks.total === null ? -1 : total + (compact ? 0 : 1)}
  data-dated={showDate || undefined}
  data-compact={compact || undefined}
  style:--end="{endWidth}px"
>
  {#if !compact}
    <div class="track-head" role="rowgroup" data-stuck={stuck} bind:this={head}>
      <div class="track-line" role="row" aria-rowindex="1">
        <span class="track-number" role="columnheader">#</span>
        <span role="columnheader">Title</span>
        <span class="track-album" role="columnheader">Album</span>
        {#if showDate}<span class="track-date" role="columnheader">Date added</span>{/if}
        <span class="track-source" role="columnheader"><span class="sr-only">Source</span></span>
        <span class="track-end" role="columnheader">
          <ChromeIcon name="clock" />
          <span class="sr-only">Duration</span>
        </span>
      </div>
    </div>
  {/if}

  <!-- As tall as the whole list, so the scrollbar is true. Rows are placed in it. -->
  <div class="track-body" role="rowgroup" style:height="{total * ROW_HEIGHT}px" {@attach follow}>
    {#each positions as position (position)}
      {@const track = tracks.row(position)}
      <!-- A filtered row says its own place in the whole list. -->
      {@const place = track?.position ?? position}
      <!-- A song waiting for its match plays only on the Spotify playback account. -->
      {@const waiting = track?.unmatched === true && !connected()}
      {@const playable = track !== undefined && !waiting && !track.unplayable}
      {@const current =
        track && now?.trackId === track.id ? (now.playing ? 'playing' : 'paused') : undefined}
      <div
        class="track-line track-row"
        role="row"
        aria-rowindex={position + (compact ? 1 : 2)}
        aria-current={current ? 'true' : undefined}
        style:height="{ROW_HEIGHT}px"
        style:transform="translateY({position * ROW_HEIGHT}px)"
        data-track-row
        data-unmatched={waiting || undefined}
        data-unplayable={track?.unplayable}
        {...rowMenu.handler(track?.title ?? '', () => track ? buildTrackMenuItems({
          track,
          playable,
          connected: connected(),
          onqueue: onqueue ? (placement) => onqueue(track.id, placement, track.title) : undefined,
          onadd: onadd ? () => onadd(track) : undefined,
          radio,
          isLiked: liked ? liked(track.id) : undefined,
          onlike: onlike ? () => onlike(track.id) : undefined,
          onremove: onremove ? () => onremove(place, track) : undefined,
          onmoveup: onmove && position > 0 ? () => onmove(position, track, position - 1) : undefined,
          onmovedown:
            onmove && position < total - 1 ? () => onmove(position, track, position + 1) : undefined,
          onplay: bySource ? (source) => onplay(place, source, track) : undefined,
        }) : [])}
      >
        <span class="track-number" role="cell">
          <TrackIndex number={track || !filtered ? formatNumber(place + 1) : ''} {current} {playable} />
        </span>
        {#if track}
          {@const artists = track.artists.join(', ')}
          {@const choosable = playable ? playableSources(track, connected()) : []}
          <span class="track-main" role="cell">
            <span class="track-cover">
              <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
            </span>
            <span class="min-w-0">
              <TrackTitle title={track.title} playing={current !== undefined} metaTitle={artists}>
                {#if waiting}<UnmatchedLabel /> ·
                {:else if track.unplayable}<span class="font-semibold"
                    >{UNPLAYABLE[track.unplayable]}</span
                  > ·
                {/if}{artists}
              </TrackTitle>
            </span>
            {#if playable}
              <!-- Lies over the whole row. -->
              <button
                type="button"
                class="row-play"
                aria-label="Play {track.title} by {artists}"
                onclick={(event) => {
                  releasePointerFocus(event);
                  onplay(place, undefined, track);
                }}
              ></button>
            {/if}
          </span>
          {#if !compact}
            <span class="track-album text-ink-faint truncate" role="cell" title={track.album}>
              {track.album}
            </span>
          {/if}
          {#if showDate}
            <span class="track-date text-ink-faint truncate" role="cell">
              {track.addedAt === undefined ? '' : formatDate(track.addedAt)}
            </span>
          {/if}
          {#if !compact}
            <span class="track-source" role="cell">
              {#each track.sources as tag (tag.source)}
                {#if bySource && choosable.length > 1 && choosable.includes(tag)}
                  <button
                    type="button"
                    class="source-choice"
                    aria-label="Play {track.title} on {SOURCE_NAMES[tag.source]}"
                    onclick={(event) => {
                      event.stopPropagation();
                      releasePointerFocus(event);
                      onplay(place, tag.source, track);
                    }}
                  >
                    <SourceBadge source={tag.source} badge={tag.badge} />
                  </button>
                {:else}
                  <SourceBadge source={tag.source} badge={tag.badge} />
                {/if}
              {/each}
            </span>
          {/if}
          <span class="track-end" role="cell">
            <RowActions>
              {#if onqueue && playable}
                <QueueButtons
                  title={track.title}
                  onqueue={(placement) => onqueue(track.id, placement, track.title)}
                />
              {/if}
              {#if radio && playable}
                <RadioButton title={track.title} onstart={() => radio(track.id)} />
              {/if}
              {#if onadd}
                <button
                  type="button"
                  class="row-action"
                  aria-label="Add {track.title} to a playlist"
                  title="Add to playlist"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    onadd(track);
                  }}
                >
                  <PlusIcon size={18} aria-hidden="true" />
                </button>
              {/if}
              {#if onremove}
                <button
                  type="button"
                  class="row-action"
                  aria-label="Remove {track.title} from this playlist"
                  title="Remove from this playlist"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    onremove(place, track);
                  }}
                >
                  <XIcon size={18} aria-hidden="true" />
                </button>
              {/if}
              <!-- Last, so a liked song's heart stands beside its length. -->
              {#if liked && onlike}
                <LikeButton
                  liked={liked(track.id)}
                  title={track.title}
                  ontoggle={() => onlike(track.id)}
                />
              {/if}
            </RowActions>
            <span class="track-time">
              {track.durationMs > 0 ? formatDuration(track.durationMs) : ''}
            </span>
          </span>
        {:else}
          <span role="cell">
            <span class="track-blank" aria-hidden="true"></span>
            <span class="sr-only">Loading…</span>
          </span>
          {#if !compact}<span class="track-album" role="cell"></span>{/if}
          {#if showDate}<span class="track-date" role="cell"></span>{/if}
          {#if !compact}<span class="track-source" role="cell"></span>{/if}
          <span role="cell"></span>
        {/if}
      </div>
    {/each}
  </div>
  {#if rowMenu.open}
    <ContextMenu {...rowMenu.open} onclose={() => rowMenu.close()} />
  {/if}
</div>
