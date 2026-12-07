<!-- A newer release exists. Nothing is installed from here. -->
<script lang="ts">
  import ArrowCircleUpIcon from 'phosphor-svelte/lib/ArrowCircleUpIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { releasePointerFocus } from '../focus';

  interface Props {
    version: string;
    onview: () => void;
    ondismiss: () => void;
  }

  let { version, onview, ondismiss }: Props = $props();
</script>

<div class="alert" role="status" aria-label="Update available">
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
  <button
    type="button"
    class="step"
    aria-label="Dismiss update notice"
    onclick={(event) => {
      releasePointerFocus(event);
      ondismiss();
    }}
  >
    <XIcon size={16} aria-hidden="true" />
  </button>
</div>
