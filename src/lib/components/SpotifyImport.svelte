<!-- The "Imported from Spotify" part of the Library: the import and its liked songs. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import { countLabel } from '../format';
  import type { SourceKind } from '../ipc';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import EmptyState from './EmptyState.svelte';
  import SpotifyImportControl from './SpotifyImportControl.svelte';
  import TrackTable from './TrackTable.svelte';

  interface Props {
    spotify: SpotifyStore;
    /** Called with a playable row's position in the list and its song. */
    onplay: (position: number, trackId: string, source?: SourceKind) => void;
  }

  let { spotify, onplay }: Props = $props();

  const status = $derived(spotify.status);

  const imported = $derived(spotify.status?.imported ?? 0);
  const read = $derived(spotify.status?.read ?? 0);

  // A new window only when songs have been read, as long as the list from the
  // start, so the page does not jump.
  const songs = $derived.by(() => {
    void read;
    return spotify.songs(imported);
  });

  const matched = $derived(spotify.matching?.matched ?? 0);

  // A song that has been matched can be played, so the rows in view are asked
  // for again. They stay until the answers come.
  let shown = 0;
  $effect(() => {
    const now = matched;
    untrack(() => {
      if (now === shown) return;
      shown = now;
      songs.refresh();
    });
  });
</script>

<SpotifyImportControl {spotify} />

{#if status}
  {#if status.imported > 0}
    <section class="mt-6" aria-labelledby="library-spotify">
      <h2 id="library-spotify" class="shelf-title mb-2">
        Imported from Spotify <span class="text-ink-faint text-[15px] font-normal">
          {countLabel(status.imported, 'song', 'songs')}
        </span>
      </h2>
      <TrackTable
        tracks={songs}
        labelledby="library-spotify"
        onplay={(position, source) => {
          const row = songs.row(position);
          if (row) onplay(position, row.id, source);
        }}
      />
    </section>
  {:else if status.state === 'idle'}
    <EmptyState Icon={DownloadSimpleIcon} title="Nothing imported yet">
      Lumen reads your Spotify liked songs and playlists once, after you log in. It forgets the
      sign-in once the import is done and matching has looked up your songs.
    </EmptyState>
  {/if}
{/if}
