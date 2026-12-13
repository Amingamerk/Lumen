<!-- What an imported service offers: an update, and a full import in a menu. -->
<script lang="ts">
  import DotsThreeIcon from 'phosphor-svelte/lib/DotsThreeIcon';
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import ContextMenu from './ui/ContextMenu.svelte';
  import IconButton from './ui/IconButton.svelte';
  import { MenuState } from './ui/menu.svelte';

  interface Props {
    onupdate: () => void;
    onimport: () => void;
  }

  let { onupdate, onimport }: Props = $props();

  const menu = new MenuState();

  function more(event: MouseEvent) {
    menu.show(event, 'Import', [
      { label: 'Import again', Icon: DownloadSimpleIcon, onselect: onimport },
    ]);
  }
</script>

<button type="button" class="chip" onclick={onupdate}>Update</button>
<IconButton label="More import actions" size="sm" aria-haspopup="menu" onclick={more}>
  <DotsThreeIcon size={20} weight="bold" aria-hidden="true" />
</IconButton>

{#if menu.open}
  <ContextMenu {...menu.open} onclose={() => menu.close()} />
{/if}
