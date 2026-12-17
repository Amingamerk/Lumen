<!-- A newer release exists. Nothing is installed from here. -->
<script lang="ts">
  import ArrowCircleUpIcon from 'phosphor-svelte/lib/ArrowCircleUpIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { escapeCloses } from '../dismissed.svelte';
  import { releasePointerFocus } from '../focus';
  import IconButton from './ui/IconButton.svelte';

  interface Props {
    version: string;
    onview: () => void;
    ondismiss: () => void;
  }

  let { version, onview, ondismiss }: Props = $props();
</script>

<div
  class="alert items-center"
  data-info=""
  role="status"
  aria-label="Update available"
  {@attach escapeCloses(ondismiss)}
>
  <div class="alert-message items-center">
    <ArrowCircleUpIcon size={20} weight="fill" aria-hidden="true" />
    <p class="flex-1">Lumen {version} is available.</p>
  </div>
  <button
    type="button"
    class="chip shrink-0"
    onclick={(event) => {
      releasePointerFocus(event);
      onview();
    }}
  >
    View release
  </button>
  <IconButton label="Dismiss update notice" size="sm" onclick={() => ondismiss()}>
    <XIcon size={16} aria-hidden="true" />
  </IconButton>
</div>
