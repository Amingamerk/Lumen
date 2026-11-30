<!-- The button on a song row or the player bar that starts a radio from that song. -->
<script lang="ts">
  import BroadcastIcon from 'phosphor-svelte/lib/BroadcastIcon';
  import { releasePointerFocus } from '../focus';

  interface Props {
    title: string;
    onstart: () => void;
  }

  let { title, onstart }: Props = $props();
</script>

<button
  type="button"
  class="row-action"
  aria-label="Start radio from {title}"
  title="Start radio"
  onclick={(event) => {
    releasePointerFocus(event);
    onstart();
  }}
>
  <BroadcastIcon size={18} aria-hidden="true" />
</button>
