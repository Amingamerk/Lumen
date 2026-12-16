<!-- The "Imported from SoundCloud" part of the Library: the import and its liked songs. -->
<script lang="ts">
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import { countLabel, formatNumber } from '../format';
  import { updateStep } from '../libraryUpdate';
  import type { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { QueuePlacement, SoundcloudStatus } from '../ipc';
  import EmptyState from './EmptyState.svelte';
  import UpdateActions from './UpdateActions.svelte';
  import TrackTable from './TrackTable.svelte';

  interface Props {
    imports: SoundcloudImportStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The SoundCloud sign-in, which an import reads through; `null` until known. */
    account: SoundcloudStatus['account'] | null;
    /** Whether the liked songs are listed under the header. */
    showSongs?: boolean;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens Settings, where SoundCloud is connected. */
    onsettings: () => void;
  }

  let { imports, library, playlists, account, showSongs = true, onqueue, onsettings }: Props = $props();

  const status = $derived(imports.status);
  const connected = $derived(account === 'connected');
  const disconnected = $derived(account !== null && !connected);

  /** What the button that goes on says, if there is one in this state. */
  const START = {
    idle: 'Import from SoundCloud',
    done: 'Import from SoundCloud',
    paused: 'Resume import',
    stopped: 'Try again',
    importing: null,
  } as const;

  const imported = $derived(imports.status?.imported ?? 0);
  const read = $derived(imports.status?.read ?? 0);

  // A new window only when songs have been read, as long as the list from the
  // start, so the page does not jump.
  const songs = $derived.by(() => {
    void read;
    return imports.songs(imported);
  });
</script>

{#if imports.error}
  <p class="account-note mt-6" role="alert">
    The SoundCloud import is not available. Details: {imports.error}
  </p>
{/if}

{#if status}
  {@const start = START[status.state]}
  <div class="service-bar">
    <div class="service-status" role="status">
    {#if status.state === 'importing' && status.update}
      <p>{updateStep(status)}</p>
    {:else if status.state === 'importing'}
      <p>
        {#if status.playlists}
          Importing playlists: {formatNumber(status.playlists.done)} of
          {formatNumber(status.playlists.total)}
        {:else}
          Importing your likes: {formatNumber(status.read)} read
        {/if}
      </p>
    {:else if status.state === 'paused'}
      <p>The last import was not finished.</p>
    {:else if status.state === 'stopped'}
      <p>The {status.update ? 'update' : 'import'} stopped: {status.message}.</p>
    {:else if status.state === 'done'}
      <p>{status.update ? 'Update finished' : 'Import finished'}</p>
    {/if}
      {#if disconnected}
        <p>
          {account === 'expired'
            ? 'Your SoundCloud sign-in has expired.'
            : 'SoundCloud is not connected.'}
          Connect it in Settings to import or update.
        </p>
      {/if}
    </div>

    <div class="service-actions">
    {#if disconnected}
      <button type="button" class="chip" onclick={onsettings}>Open Settings</button>
    {:else if status.updatable && connected}
      <UpdateActions
        onupdate={() => void imports.update()}
        onimport={() => void imports.start()}
      />
    {:else if start && connected}
      <button type="button" class="chip" onclick={() => void imports.start()}>{start}</button>
    {/if}
    {#if status.state !== 'idle' && status.state !== 'done'}
      <button type="button" class="chip" onclick={() => void imports.cancel()}>
        Cancel {status.update ? 'update' : 'import'}
      </button>
    {/if}
    </div>
  </div>

  {#if !showSongs}
    <!-- The page lists what else was imported. -->
  {:else if status.imported > 0}
    <section class="mt-6" aria-labelledby="library-soundcloud">
      <h2 id="library-soundcloud" class="shelf-title mb-2">
        Imported from SoundCloud <span class="text-ink-faint text-[15px] font-normal">
          {countLabel(status.imported, 'song', 'songs')}
        </span>
      </h2>
      <TrackTable
        tracks={songs}
        labelledby="library-soundcloud"
        onplay={(position, source) => {
          const row = songs.row(position);
          if (row) void library.play({ kind: 'soundcloud' }, position, row.id, source);
        }}
        liked={(id) => library.isLiked(id)}
        onlike={(id) => void library.toggle(id)}
        {onqueue}
        onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
      />
    </section>
  {:else if status.state === 'idle'}
    <EmptyState Icon={DownloadSimpleIcon} title="Nothing imported yet">
      Import your likes and playlists. Lumen reads them once, when you ask.
    </EmptyState>
  {/if}
{/if}
