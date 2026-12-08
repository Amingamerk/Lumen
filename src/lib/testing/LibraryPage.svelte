<!-- Draws the Library page wired like App does: artists read off the store, asked for through it. -->
<script lang="ts">
  import Library from '../../routes/Library.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import type { YoutubeImportStore } from '../stores/youtubeImport.svelte';
  import type { AccountStatus } from '../ipc';

  interface Own {
    playlists: PlaylistsStore;
    library: LibraryStore;
    spotify: SpotifyStore;
    soundcloudImport: SoundcloudImportStore;
    youtubeImport: YoutubeImportStore;
    account?: AccountStatus | null;
  }

  let {
    playlists,
    library,
    spotify,
    soundcloudImport,
    youtubeImport,
    account = 'connected',
  }: Own = $props();
</script>

<Library
  {playlists}
  {library}
  {spotify}
  {soundcloudImport}
  {youtubeImport}
  {account}
  artists={library.artists}
  onwantartists={() => void library.loadArtists()}
  onartist={() => {}}
  onopen={() => {}}
  onqueue={() => {}}
  onsettings={() => {}}
/>
