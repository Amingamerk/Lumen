<!--
  Home's compact tiles: playlists played lately, which open, and songs played
  lately, which play.
-->
<script lang="ts">
  import { releasePointerFocus } from '../focus';
  import type { QuickPick, TrackRow } from '../ipc';
  import { usePlayback } from '../playback';
  import CoverArt from './CoverArt.svelte';

  interface Props {
    picks: QuickPick[];
    /** The id of the song that is playing. */
    playing?: string | null;
    onplay: (track: TrackRow) => void;
    onopen: (id: string) => void;
  }

  let { picks, playing = null, onplay, onopen }: Props = $props();

  const connected = usePlayback();
</script>

<ul class="quick-picks" aria-label="Quick picks">
  {#each picks as pick (pick.kind === 'song' ? pick.track.id : pick.playlist.id)}
    <li class="min-w-0">
      {#if pick.kind === 'playlist'}
        {@const { id, name, coverTrack } = pick.playlist}
        <a
          class="quick-tile"
          href="#playlist/{id}"
          draggable="false"
          title={name}
          aria-label="Open playlist {name}"
          onclick={(event) => {
            event.preventDefault();
            onopen(id);
          }}
        >
          <span class="quick-art"><CoverArt title={name} trackId={coverTrack} /></span>
          <span class="quick-title">{name}</span>
        </a>
      {:else}
        {@const track = pick.track}
        {@const off = !!track.unplayable || (track.unmatched === true && !connected())}
        <button
          type="button"
          class="quick-tile"
          title={track.title}
          aria-label="Play {track.title}, {track.artists.join(', ')}"
          aria-current={playing === track.id ? 'true' : undefined}
          disabled={off}
          onclick={(event) => {
            if (off) return;
            releasePointerFocus(event);
            onplay(track);
          }}
        >
          <span class="quick-art">
            <CoverArt title={track.title} trackId={track.hasArt ? track.id : null} />
          </span>
          <span class="quick-title">{track.title}</span>
        </button>
      {/if}
    </li>
  {/each}
</ul>

<style>
  /* Compact tiles, two to four across: never more than four rows of them. */
  .quick-picks {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  @container (min-width: 720px) {
    .quick-picks {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  @container (min-width: 980px) {
    .quick-picks {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
  }

  .quick-tile {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-row);
    background: var(--color-raise);
    font-weight: 600;
    text-align: left;
    user-select: none;
  }

  .quick-tile:hover {
    background: var(--color-lit);
  }

  .quick-tile:disabled {
    background: var(--color-raise);
    cursor: default;
    opacity: 0.5;
  }

  .quick-tile[aria-current='true'] .quick-title {
    color: var(--color-lume-hi);
  }

  .quick-art {
    flex: none;
    width: 56px;
    height: 56px;
  }

  .quick-art :global(.art) {
    border-radius: 0;
  }

  .quick-title {
    display: -webkit-box;
    overflow: hidden;
    padding-right: 12px;
    line-height: 1.3;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  @media (prefers-reduced-motion: no-preference) {
    .quick-tile {
      transition: background-color var(--duration-hover) var(--ease-glide);
    }
  }
</style>
