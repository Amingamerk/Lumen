<!-- Draws the Library page wired like App does: artists read off the store, asked for through it. -->
<script lang="ts">
  import Library from '../../routes/Library.svelte';
  import type { LibraryStore } from '../stores/library.svelte';
  import type { PlaylistsStore } from '../stores/playlists.svelte';
  import type { SoundcloudImportStore } from '../stores/soundcloudImport.svelte';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import type { YoutubeImportStore } from '../stores/youtubeImport.svelte';
  import type { AccountStatus, SoundcloudStatus } from '../ipc';
  import { soundcloudStatus } from './fixtures';

  interface Own {
    playlists: PlaylistsStore;
    library: LibraryStore;
    spotify: SpotifyStore;
    soundcloudImport: SoundcloudImportStore;
    youtubeImport: YoutubeImportStore;
    account?: AccountStatus | null;
    soundcloud?: SoundcloudStatus | null;
    onqueue?: (trackId: string) => void;
    onsettings?: () => void;
  }

  let {
    playlists,
    library,
    spotify,
    soundcloudImport,
    youtubeImport,
    account = 'connected',
    soundcloud = soundcloudStatus({ account: 'connected' }),
    onqueue = () => {},
    onsettings = () => {},
  }: Own = $props();
</script>

<Library
  {playlists}
  {library}
  {spotify}
  {soundcloudImport}
  {youtubeImport}
  {account}
  {soundcloud}
  artists={library.artists}
  onwantartists={() => void library.loadArtists()}
  onartist={() => {}}
  onopen={() => {}}
  {onqueue}
  {onsettings}
/>
