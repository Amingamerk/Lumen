<!-- In place of a list's songs when its filter box leaves none. -->
<script lang="ts">
  import MusicNotesIcon from '../icons/MusicNotesIcon.svelte';
  import EmptyState from './EmptyState.svelte';

  let { text }: { text: string } = $props();
</script>

<EmptyState Icon={MusicNotesIcon} title="Nothing matches">
  No song here has “{text}” in its title, artist or album. Press Escape in the search box to see
  every song.
</EmptyState>
