<script lang="ts">
  import { releasePointerFocus } from '../../focus';
  import { SOURCE_NAMES } from '../../sources';
  import type { PlaylistsStore } from '../../stores/playlists.svelte';

  interface Props {
    playlists: PlaylistsStore;
  }

  let { playlists }: Props = $props();

  const uid = $props.id();
  const hiddenId = `${uid}-hidden`;
  const ignoredId = `${uid}-ignored`;
</script>

<section class="mt-9" aria-labelledby="settings-playlists">
  <h2 id="settings-playlists" class="shelf-title mb-2">Playlists</h2>
  <div class="settings-accounts">
    <p class="text-ink-faint text-sm">
      Playlists you hide or delete stay that way when Lumen updates your library. Everything here
      stays inside Lumen: nothing changes on Spotify, SoundCloud or YouTube Music.
    </p>
    <div>
      <h3 id="{hiddenId}-title" class="text-ink-soft font-semibold">Hidden playlists</h3>
      {#if playlists.hidden?.length}
        <ul class="restore-list" aria-labelledby="{hiddenId}-title">
          {#each playlists.hidden as playlist (playlist.id)}
            <li class="setting">
              <span class="min-w-0 truncate" title={playlist.name}>{playlist.name}</span>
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
      {:else if playlists.hidden}
        <p class="text-ink-faint mt-1 text-sm">No playlists are hidden.</p>
      {/if}
    </div>
    <div>
      <h3 id="{ignoredId}-title" class="text-ink-soft font-semibold">Deleted imported playlists</h3>
      {#if playlists.ignored?.length}
        <ul class="restore-list" aria-labelledby="{ignoredId}-title">
          {#each playlists.ignored as item (`${item.kind}-${item.remoteId}`)}
            <li class="setting">
              <span class="min-w-0 truncate" title={item.name}>
                {item.name}
                <span class="text-ink-faint text-sm">· {SOURCE_NAMES[item.kind]}</span>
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
      {:else if playlists.ignored}
        <p class="text-ink-faint mt-1 text-sm">No imported playlists were deleted.</p>
      {/if}
    </div>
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
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
    padding-block: 0.75rem;
  }

  .setting + .setting {
    border-top: 1px solid var(--color-edge);
  }

  .restore-list {
    max-width: 40rem;
  }
</style>
