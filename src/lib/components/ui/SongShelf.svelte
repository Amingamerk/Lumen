<!--
  A shelf of songs as compact rows, three columns of four, paged sideways. A row
  is one button that plays its song.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { releasePointerFocus } from '../../focus';
  import CoverArt from '../CoverArt.svelte';
  import Shelf from './Shelf.svelte';
  import TrackTitle from './TrackTitle.svelte';

  export interface ShelfSong {
    id: string;
    title: string;
    /** The second line: artists, album or whatever the shelf says about it. */
    meta: string;
    hasArt: boolean;
    /** Switched off: greyed out, with nothing to press. */
    off?: boolean;
  }

  interface Props {
    title: string;
    eyebrow?: string;
    avatar?: Snippet;
    songs: ShelfSong[];
    onplay: (song: ShelfSong, index: number) => void;
    /** The id of the song that is playing. */
    playing?: string | null;
    onall?: () => void;
    allLabel?: string;
    onplayall?: () => void;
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
  }: Props = $props();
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
