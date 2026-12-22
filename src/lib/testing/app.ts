// The app, for tests that open its pages. It loads a page's code the first time
// the page is asked for, and on a busy machine that first load takes longer than
// a test waits. Importing the pages here does it before a file's first test.
// A test of when the app loads them imports App.svelte itself (startup.test.ts).
import '../../routes/Discover.svelte';
import '../../routes/HitPage.svelte';
import '../../routes/Library.svelte';
import '../../routes/Playlist.svelte';
import '../../routes/Search.svelte';
import '../../routes/Settings.svelte';
import '../components/MiniPlayer.svelte';
import '../components/NowPlayingView.svelte';
import '../components/PlaylistPicker.svelte';
import '../components/QueuePanel.svelte';

export { default } from '../../App.svelte';
