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
