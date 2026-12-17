<!-- The "Imported from SoundCloud" part of the Library: the import and its liked songs. -->
<script lang="ts">
  import type { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { QueuePlacement, SoundcloudStatus } from '../ipc';
  import ServiceImport from './ServiceImport.svelte';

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

  let props: Props = $props();
</script>

<ServiceImport service="soundcloud" {...props} />
