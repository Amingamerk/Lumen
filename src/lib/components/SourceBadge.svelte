<script lang="ts">
  import type { SourceTag } from '../ipc';
  import { SOURCE_NAMES } from '../sources';

  let { source, badge, unplayable }: SourceTag = $props();
</script>

<span
  class="badge"
  data-source={source}
  data-barred={unplayable || undefined}
  title={unplayable ? `${SOURCE_NAMES[source]}, cannot be played` : SOURCE_NAMES[source]}
  translate="no"
>
  {badge}{#if unplayable}<span class="sr-only">, cannot be played</span>{/if}
</span>
