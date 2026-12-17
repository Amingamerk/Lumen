<!--
  A shelf of songs as compact rows, three columns of four, paged sideways. A row
  is one button that plays its song.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { releasePointerFocus } from '../../focus';
  import type { QueuePlacement, SourceKind, TrackRow } from '../../ipc';
  import CoverArt from '../CoverArt.svelte';
  import Shelf from './Shelf.svelte';
  import TrackTitle from './TrackTitle.svelte';
  import { MenuState } from './menu.svelte';
  import ContextMenu from './ContextMenu.svelte';
  import { buildTrackMenuItems } from '../../trackMenu';
  import { useRadio } from '../../radio';
  import type { LibraryStore } from '../../stores/library.svelte';

  export interface ShelfSong {
    id: string;
    title: string;
    /** The second line: artists, album or whatever the shelf says about it. */
    meta: string;
    hasArt: boolean;
    /** Switched off: greyed out, with nothing to press. */
    off?: boolean;
    /** Backing catalog track metadata, enabling source choice and full row menu actions. */
    track?: TrackRow;
  }

  interface Props {
    title: string;
    eyebrow?: string;
    avatar?: Snippet;
    songs: ShelfSong[];
    onplay: (song: ShelfSong, index: number, source?: SourceKind) => void;
    /** The id of the song that is playing. */
    playing?: string | null;
    onall?: () => void;
    allLabel?: string;
    onplayall?: () => void;
    /** Likes the songs from the menu, and learns which are liked. */
    library?: LibraryStore;
    onqueue?: (trackId: string, placement: QueuePlacement, title: string) => void;
    onadd?: (track: TrackRow) => void;
  }

  let {
    title,
    eyebrow,
    avatar,
    songs,
    onplay,
    playing = null,
    onall,
    allLabel,
    onplayall,
    library,
    onqueue,
    onadd,
  }: Props = $props();

  const radio = useRadio();
  const shelfMenu = new MenuState();

  function trackFor(song: ShelfSong): TrackRow {
    return (
      song.track ?? {
        id: song.id,
        title: song.title,
        artists: [song.meta],
        sources: [],
        durationMs: 0,
        album: '',
        hasArt: song.hasArt,
        unplayable: song.off ? 'blocked' : undefined,
      }
    );
  }

  $effect(() => {
    if (library) void library.watch(songs.map((song) => song.id));
  });
</script>

<Shelf {title} {eyebrow} {avatar} {onall} {allLabel} {onplayall} layout="songs">
  {#each songs as song, index (song.id)}
    <li>
      <button
        type="button"
        class="song-tile"
        disabled={song.off}
        aria-label="Play {song.title}, {song.meta}"
        aria-current={playing === song.id ? 'true' : undefined}
        onclick={(event) => {
          if (song.off) return;
          releasePointerFocus(event);
          onplay(song, index);
        }}
        {...(!song.off
          ? shelfMenu.handler(song.title, () => {
              const track = trackFor(song);
              return buildTrackMenuItems({
                track,
                playable: !song.off,
                onplay: (source) => onplay(song, index, source),
                onqueue: onqueue ? (placement, title) => onqueue(song.id, placement, title) : undefined,
                radio: radio && !song.off ? (id) => radio(id) : undefined,
                onadd: onadd ? () => onadd(track) : undefined,
                isLiked: library?.isLiked(song.id),
                onlike: library ? () => void library.toggle(song.id) : undefined,
              });
            })
          : {})}
      >
        <span class="song-tile-art">
          <CoverArt title={song.title} trackId={song.hasArt ? song.id : null} />
        </span>
        <span class="song-tile-text">
          <TrackTitle title={song.title} playing={playing === song.id} metaTitle={song.meta}>
            {song.meta}
          </TrackTitle>
        </span>
      </button>
    </li>
  {/each}
</Shelf>
{#if shelfMenu.open}
  <ContextMenu {...shelfMenu.open} onclose={() => shelfMenu.close()} />
{/if}
