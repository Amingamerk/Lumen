<!-- Why a song with no match is greyed out. -->
<script lang="ts">
  import { useSwitchedOff } from '../playback';

  const switchedOff = useSwitchedOff();
  const HINT = 'Turn it on in Settings to play this song.';
</script>

{#if switchedOff()}
  <span class="font-semibold" title={HINT}>Spotify playback is off<span class="sr-only">. {HINT}</span></span>
{:else}
  <span class="font-semibold">Not matched yet</span>
{/if}
