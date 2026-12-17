<!--
  What an imported service offers: an update, and a menu with a full import and
  anything else the service has. Without `onupdate` only the menu is drawn.
-->
<script lang="ts">
  import DotsThreeIcon from 'phosphor-svelte/lib/DotsThreeIcon';
  import DownloadSimpleIcon from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import ContextMenu from './ui/ContextMenu.svelte';
  import IconButton from './ui/IconButton.svelte';
  import { MenuState, type MenuItem } from './ui/menu.svelte';

  interface Props {
    onupdate?: () => void;
    /** Offered in the menu as "Import again". */
    onimport?: () => void;
    /** More entries for the menu, after "Import again". */
    extra?: MenuItem[];
  }

  let { onupdate, onimport, extra = [] }: Props = $props();

  const menu = new MenuState();

  const items = $derived<MenuItem[]>([
    ...(onimport
      ? [{ label: 'Import again', Icon: DownloadSimpleIcon, onselect: onimport }]
      : []),
    ...extra,
  ]);
</script>

{#if onupdate}
  <button type="button" class="chip" onclick={onupdate}>Update</button>
{/if}
{#if items.length > 0}
  <IconButton
    label="More import actions"
    size="sm"
    aria-haspopup="menu"
    onclick={(event: MouseEvent) => menu.show(event, 'Import', items)}
  >
    <DotsThreeIcon size={20} weight="bold" aria-hidden="true" />
  </IconButton>
{/if}

{#if menu.open}
  <ContextMenu {...menu.open} onclose={() => menu.close()} />
{/if}
