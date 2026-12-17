<!-- The "Imported from YouTube Music" part of the Library: the import and its liked songs. -->
<script lang="ts">
  import type { YoutubeImportStore } from '../stores/youtubeImport.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { AccountStatus, QueuePlacement } from '../ipc';
  import ServiceImport from './ServiceImport.svelte';

  interface Props {
    imports: YoutubeImportStore;
    library: LibraryStore;
    playlists: PlaylistsStore;
    /** The YouTube Music sign-in, which an import reads through. */
    account: AccountStatus | null;
    /** Whether the liked songs are listed under the header. */
    showSongs?: boolean;
    onqueue: (trackId: string, placement: QueuePlacement, title: string) => void;
    /** Opens Settings, where YouTube Music is connected. */
    onsettings: () => void;
  }

  let props: Props = $props();
</script>

<ServiceImport service="youtube" {...props} />
