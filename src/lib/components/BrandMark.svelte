<!-- The Lumen wordmark. An image keeps the SVG's gradient ids out of the page. -->
<script lang="ts">
  import icon from '../../../src-tauri/icons/lumen-icon-small.svg';
  import logo from '../assets/lumen-logo.svg';

  /** `compact` is the square mark, for where the wordmark does not fit. */
  let { compact = false }: { compact?: boolean } = $props();
</script>

{#if compact}
  <img class="brand-mark" src={icon} alt="Lumen" width="32" height="32" draggable="false" />
{:else}
  <img class="brand-logo" src={logo} alt="Lumen" width="120" height="40" draggable="false" />
{/if}
