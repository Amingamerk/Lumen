<!-- Chooses the playlist a song goes into, or makes a new one for it. -->
<script lang="ts">
  import PlusIcon from 'phosphor-svelte/lib/PlusIcon';
  import { releasePointerFocus } from '../focus';
  import { countLabel } from '../format';
  import type { PlaylistSummary } from '../ipc';
  import Dialog from './ui/Dialog.svelte';

  interface Props {
    /** The song's title, so the person knows which one. */
    title: string;
    /** `null` until Rust has said. */
    playlists: PlaylistSummary[] | null;
    onchoose: (playlistId: string) => void;
    /** Makes a playlist holding the song. */
    oncreate: (name: string) => void;
    onclose: () => void;
  }

  let { title, playlists, onchoose, oncreate, onclose }: Props = $props();

  /** An imported playlist is Spotify's: no song can be added to it here. */
  const mine = $derived(playlists?.filter((playlist) => !playlist.importedFrom));

  let name = $state('');

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (name.trim()) oncreate(name);
  }
</script>

<Dialog title={`Add “${title}” to a playlist`} initial="button, input" {onclose}>
  {#if mine?.length}
    <ul class="picker-list scroller">
      {#each mine as playlist (playlist.id)}
        <li>
          <button
            type="button"
            class="nav-link h-11 w-full justify-between gap-3"
            onclick={(event) => {
              releasePointerFocus(event);
              onchoose(playlist.id);
            }}
          >
            <span class="min-w-0 truncate">{playlist.name}</span>
            <span class="text-ink-faint flex-none text-[13px] tabular-nums">
              {countLabel(playlist.trackCount, 'song', 'songs')}
            </span>
          </button>
        </li>
      {/each}
    </ul>
  {:else if playlists}
    <p class="text-ink-soft text-[15px]">
      You have no playlists of your own yet. Make the first one here.
    </p>
  {/if}

  <form class="flex gap-2" onsubmit={submit}>
    <input
      class="picker-name"
      type="text"
      name="playlist-name"
      aria-label="Name of a new playlist"
      placeholder="New playlist…"
      autocomplete="off"
      spellcheck="false"
      bind:value={name}
    />
    <button type="submit" class="chip" disabled={!name.trim()}>
      <PlusIcon size={16} aria-hidden="true" />
      <span class="ml-1">Make and add</span>
    </button>
  </form>
</Dialog>
