<!-- Shared "Imported from YouTube Music / SoundCloud" view: the import bar and its liked songs. -->
<script lang="ts">
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import { countLabel, formatNumber } from '../format';
  import { updateStep } from '../libraryUpdate';
  import type { ServiceImportStatus, ServiceImportStore } from '../stores/serviceImport.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { AccountStatus, QueuePlacement, SoundcloudStatus } from '../ipc';
  import EmptyState from './EmptyState.svelte';
  import UpdateActions from './UpdateActions.svelte';
  import TrackTable from './TrackTable.svelte';

  export type ImportServiceKind = 'youtube' | 'soundcloud';

  const SERVICE_COPY: Record<
    ImportServiceKind,
    { name: string; itemsNoun: string; headingId: string }
  > = {
    youtube: {
      name: 'YouTube Music',
      itemsNoun: 'liked songs',
      headingId: 'library-youtube',
    },
    soundcloud: {
      name: 'SoundCloud',
      itemsNoun: 'likes',
      headingId: 'library-soundcloud',
    },
  };

  interface Props {
    service: ImportServiceKind;
    imports: ServiceImportStore<ServiceImportStatus>;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The service sign-in, which an import reads through; `null` until known. */
    account: AccountStatus | SoundcloudStatus['account'] | null;
    /** Whether the liked songs are listed under the header. */
    showSongs?: boolean;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens Settings, where the service is connected. */
    onsettings: () => void;
  }

  let {
    service,
    imports,
    library,
    playlists,
    account,
    showSongs = true,
    onqueue,
    onsettings,
  }: Props = $props();

  const copy = $derived(SERVICE_COPY[service]);
  const status = $derived(imports.status);
  const connected = $derived(account === 'connected');
  const disconnected = $derived(account !== null && !connected);

  /** What the button that goes on says, if there is one in this state. */
  const startLabel = $derived.by(() => {
    if (!status) return null;
    switch (status.state) {
      case 'idle':
      case 'done':
        return `Import from ${copy.name}`;
      case 'paused':
        return 'Resume import';
      case 'stopped':
        return 'Try again';
      case 'importing':
        return null;
    }
  });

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
    The {copy.name} import is not available. Details: {imports.error}
  </p>
{/if}

{#if status}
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
            Importing your {copy.itemsNoun}: {formatNumber(status.read)} read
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
            ? `Your ${copy.name} sign-in has expired.`
            : `${copy.name} is not connected.`}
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
      {:else if startLabel && connected}
        <button type="button" class="chip" onclick={() => void imports.start()}>
          {startLabel}
        </button>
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
    <section class="mt-6" aria-labelledby={copy.headingId}>
      <h2 id={copy.headingId} class="shelf-title mb-2">
        Imported from {copy.name}
        <span class="text-ink-faint text-[15px] font-normal">
          {countLabel(status.imported, 'song', 'songs')}
        </span>
      </h2>
      <TrackTable
        tracks={songs}
        labelledby={copy.headingId}
        onplay={(position, source) => {
          const row = songs.row(position);
          if (row) void library.play({ kind: service }, position, row.id, source);
        }}
        liked={(id) => library.isLiked(id)}
        onlike={(id) => void library.toggle(id)}
        {onqueue}
        onadd={(row) => playlists.choose({ trackId: row.id, title: row.title })}
      />
    </section>
  {:else if status.state === 'idle'}
    <EmptyState Icon={DownloadSimpleIcon} title="Nothing imported yet">
      Import your {copy.itemsNoun} and playlists. Lumen reads them once, when you ask.
    </EmptyState>
  {/if}
{/if}
