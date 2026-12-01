<!-- The "Imported from Spotify" part of the Library: the import and its liked songs. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import { countLabel, formatNumber } from '../format';
  import type { SourceKind } from '../ipc';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import EmptyState from './EmptyState.svelte';
  import TrackTable from './TrackTable.svelte';

  interface Props {
    spotify: SpotifyStore;
    /** Called with a playable row's position in the list and its song. */
    onplay: (position: number, trackId: string, source?: SourceKind) => void;
  }

  let { spotify, onplay }: Props = $props();

  const status = $derived(spotify.status);

  /** What the button that goes on says, if there is one in this state. */
  const START = {
    idle: 'Import from Spotify',
    done: 'Import from Spotify',
    paused: 'Resume import',
    stopped: 'Try again',
    expired: 'Log in again',
    importing: null,
    coolingDown: null,
  } as const;

  const imported = $derived(spotify.status?.imported ?? 0);
  const read = $derived(spotify.status?.read ?? 0);

  // A new window only when songs have been read, as long as the list from the
  // start, so the page does not jump.
  const songs = $derived.by(() => {
    void read;
    return spotify.songs(imported);
  });

  const matching = $derived(spotify.matching);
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

  const clock = (ms: number) =>
    new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
</script>

{#if spotify.error}
  <p class="account-note mt-6" role="alert">
    The Spotify import is not available. Details: {spotify.error}
  </p>
{/if}

{#if status}
  {@const start = START[status.state]}
  <div class="mt-6" role="status">
    {#if status.state === 'importing'}
      <p>
        {#if status.playlists}
          Importing playlists: {formatNumber(status.playlists.done)} of
          {formatNumber(status.playlists.total)}
        {:else if status.total === null}
          Importing your liked songs…
        {:else if status.read >= status.total}
          Reading your playlists…
        {:else}
          Importing: {formatNumber(status.read)} of {formatNumber(status.total)} songs
        {/if}
      </p>
    {:else if status.state === 'coolingDown'}
      <p>
        Spotify asked Lumen to slow down. The import goes on after {clock(status.untilMs)}.
      </p>
    {:else if status.state === 'paused'}
      <p>The import is paused because Spotify did not answer as it should.</p>
    {:else if status.state === 'stopped'}
      <p>The import stopped: {status.message}.</p>
    {:else if status.state === 'expired'}
      <p>Your Spotify sign-in expired. Log in again to go on.</p>
    {:else if status.state === 'done'}
      <p>Import finished</p>
    {/if}
  </div>

  <div class="mt-3 flex flex-wrap gap-2">
    {#if start}
      <button type="button" class="chip" onclick={() => void spotify.start()}>{start}</button>
    {/if}
    {#if status.signInKept}
      <!-- No import is left to cancel, only the sign-in to forget. -->
      <button type="button" class="chip" onclick={() => void spotify.cancel()}>
        Forget Spotify sign-in
      </button>
    {:else if status.state !== 'idle' && status.state !== 'done'}
      <button type="button" class="chip" onclick={() => void spotify.cancel()}>
        Cancel import
      </button>
    {/if}
  </div>

  {#if matching && matching.total > 0}
    <div class="mt-6" role="status">
      <p>{formatNumber(matching.matched)} of {formatNumber(matching.total)} matched</p>
      {#if matching.state === 'coolingDown'}
        <p>Matching goes on after {clock(matching.untilMs)}.</p>
      {:else if matching.state === 'waiting'}
        <p>Matching waits: {matching.message}.</p>
      {/if}
    </div>
    {#if matching.state === 'waiting'}
      <button type="button" class="chip mt-3" onclick={() => void spotify.resumeMatching()}>
        Resume matching
      </button>
    {/if}
  {/if}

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
