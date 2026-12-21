<!-- Asks before a playlist is deleted, from the sidebar menu or the playlist page. -->
<script lang="ts">
  import type { PlaylistSummary } from '../ipc';
  import Button from './ui/Button.svelte';
  import Dialog from './ui/Dialog.svelte';

  interface Props {
    playlist: PlaylistSummary;
    /** Why the last try failed, if it did. */
    error: string | null;
    /** Whether Rust is deleting it right now. */
    busy: boolean;
    onconfirm: () => void;
    oncancel: () => void;
  }

  let { playlist, error, busy, onconfirm, oncancel }: Props = $props();

  const uid = $props.id();
</script>

<Dialog
  title="Delete this playlist?"
  initial="[data-safe-action]"
  describedBy="{uid}-detail"
  onclose={oncancel}
>
  <div id="{uid}-detail" class="text-ink-soft flex flex-col gap-3 text-[15px]">
    <p>
      <strong class="text-ink break-words">{playlist.name}</strong> and its entries are removed from
      Lumen. The songs stay in your library.
    </p>
    {#if error}<p class="text-ember" role="alert">{error}</p>{/if}
  </div>

  <div class="flex flex-wrap justify-end gap-2">
    <!-- Takes the keyboard, so Enter keeps the playlist. -->
    <Button variant="secondary" size="sm" data-safe-action onclick={oncancel}>Keep it</Button>
    <Button
      class="btn-danger"
      size="sm"
      disabled={busy}
      aria-label="Delete the playlist {playlist.name}"
      onclick={onconfirm}
    >
      Delete playlist
    </Button>
  </div>
</Dialog>
