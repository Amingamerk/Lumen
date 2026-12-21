<script lang="ts">
  import { releasePointerFocus } from '../../focus';
  import { SOURCE_BADGES } from '../../sources';
  import type { PlaylistsStore } from '../../stores/playlists.svelte';
  import SourceBadge from '../SourceBadge.svelte';
  import RestoreDisclosure from './RestoreDisclosure.svelte';

  interface Props {
    playlists: PlaylistsStore;
  }

  let { playlists }: Props = $props();
</script>

<section class="mt-9" aria-labelledby="settings-playlists">
  <h2 id="settings-playlists" class="shelf-title mb-2">Playlists</h2>
  <div class="settings-accounts">
    <p class="text-ink-faint text-sm">
      Playlists you hide or delete stay that way when Lumen updates your library. Everything here
      stays inside Lumen: nothing changes on Spotify, SoundCloud or YouTube Music.
    </p>
    {#if playlists.hidden?.length}
      <RestoreDisclosure title="Hidden playlists" count={playlists.hidden.length}>
        <ul class="restore-list">
          {#each playlists.hidden as playlist (playlist.id)}
            <li class="setting">
              <span class="flex min-w-0 items-center gap-2">
                {#if playlist.importedFrom}
                  <SourceBadge
                    source={playlist.importedFrom}
                    badge={SOURCE_BADGES[playlist.importedFrom]}
                  />
                {/if}
                <span class="min-w-0 truncate" title={playlist.name}>{playlist.name}</span>
              </span>
              <button
                type="button"
                class="btn btn-secondary btn-md flex-none"
                aria-label="Show {playlist.name} again"
                onclick={(event) => {
                  releasePointerFocus(event);
                  void playlists.setHidden(playlist.id, false);
                }}
              >
                Unhide
              </button>
            </li>
          {/each}
        </ul>
      </RestoreDisclosure>
    {:else}
      <div>
        <h3 class="text-ink-soft font-semibold">Hidden playlists</h3>
        {#if playlists.hidden}
          <p class="text-ink-faint mt-1 text-sm">No playlists are hidden.</p>
        {/if}
      </div>
    {/if}
    {#if playlists.ignored?.length}
      <RestoreDisclosure title="Deleted imported playlists" count={playlists.ignored.length}>
        <ul class="restore-list">
          {#each playlists.ignored as item (`${item.kind}-${item.remoteId}`)}
            <li class="setting">
              <span class="flex min-w-0 items-center gap-2">
                <SourceBadge source={item.kind} badge={SOURCE_BADGES[item.kind]} />
                <span class="min-w-0 truncate" title={item.name}>{item.name}</span>
              </span>
              <button
                type="button"
                class="btn btn-secondary btn-md flex-none"
                aria-label="Import {item.name} again"
                onclick={(event) => {
                  releasePointerFocus(event);
                  void playlists.restoreIgnored(item);
                }}
              >
                Restore
              </button>
            </li>
          {/each}
        </ul>
        <p class="text-ink-faint mt-1 text-sm">
          A restored playlist comes back the next time you update your library.
        </p>
      </RestoreDisclosure>
    {:else}
      <div>
        <h3 class="text-ink-soft font-semibold">Deleted imported playlists</h3>
        {#if playlists.ignored}
          <p class="text-ink-faint mt-1 text-sm">No imported playlists were deleted.</p>
        {/if}
      </div>
    {/if}
    {#if playlists.error}<p class="text-sm" role="alert">{playlists.error}</p>{/if}
  </div>
</section>

<style>
  .settings-accounts {
    display: grid;
    gap: 0.75rem;
    max-width: 40rem;
  }

  .setting {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
    padding-block: 0.5rem;
  }

  .setting + .setting {
    border-top: 1px solid var(--color-edge);
  }

  .restore-list {
    max-width: 40rem;
  }
</style>
