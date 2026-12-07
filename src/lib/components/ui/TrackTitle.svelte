<!-- A track row's two lines: the title, then the artists or whatever the list says about it. -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    title: string;
    /** The song that is playing has its title in the accent. */
    playing?: boolean;
    /** The tooltip of the second line, which may be cut off. */
    metaTitle?: string;
    /** The second line. */
    children: Snippet;
  }

  let { title, playing = false, metaTitle, children }: Props = $props();
</script>

<span class="track-title" data-playing={playing || undefined} {title}>{title}</span>
<span class="track-meta" title={metaTitle}>{@render children()}</span>
