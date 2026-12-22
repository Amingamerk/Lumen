<!--
  Chooses the playlist a song goes into, or makes a new one for it. Without a
  song it only asks for the name of the playlist the Queue is saved as.
-->
<script lang="ts">
  import PlusIcon from '../icons/PlusIcon.svelte';
  import { releasePointerFocus } from '../focus';
  import { countLabel } from '../format';
  import type { PlaylistSummary } from '../ipc';
  import Dialog from './ui/Dialog.svelte';

  interface Props {
    /** The song's title, so the person knows which one. Absent for the Queue. */
    title?: string;
    /** `null` until Rust has said. */
    playlists?: PlaylistSummary[] | null;
    onchoose?: (playlistId: string) => void;
    /** Makes a playlist holding the song, or the Queue. */
    oncreate: (name: string) => void;
    /** Why the last try failed, if it did. */
    error?: string | null;
    /** Whether Rust is making the playlist right now: nothing more is sent, and it stays open. */
    busy?: boolean;
    onclose: () => void;
  }

  let {
    title,
    playlists = null,
    onchoose,
    oncreate,
    error = null,
    busy = false,
    onclose,
  }: Props = $props();

  const song = $derived(title !== undefined);

  let name = $state('');

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!busy && name.trim()) oncreate(name);
  }
</script>

<Dialog
  title={song ? `Add “${title}” to a playlist` : 'Save queue as playlist'}
  initial={song ? 'button, input' : 'input'}
  onclose={() => {
    if (!busy) onclose();
  }}
>
  {#if playlists?.length}
    <ul class="picker-list scroller">
      {#each playlists as playlist (playlist.id)}
        <li>
          <button
            type="button"
            class="nav-link h-11 w-full justify-between gap-3"
            onclick={(event) => {
              releasePointerFocus(event);
              onchoose?.(playlist.id);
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
  {:else if song && playlists}
    <p class="text-ink-soft text-[15px]">
      You have no playlists yet. Make the first one here.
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
    <button type="submit" class="chip" disabled={busy || !name.trim()}>
      {#if song}
        <PlusIcon size={16} aria-hidden="true" />
        <span class="ml-1">Make and add</span>
      {:else}
        Save
      {/if}
    </button>
  </form>
  {#if error}<p class="text-ember text-[15px]" role="alert">{error}</p>{/if}
</Dialog>
