<!-- Shared modal dialog shell: backdrop, focus trap, Escape/backdrop close, header and close button. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { dialogFocus, releasePointerFocus } from '../../focus';

  interface Props {
    title: string;
    onclose: () => void;
    /** CSS selector passed to `dialogFocus` for initial focus inside the dialog. */
    initial?: string;
    /** Optional `aria-describedby` id referencing descriptive copy inside `children`. */
    describedBy?: string;
    /** Extra classes on the dialog surface (e.g. `scroller overflow-y-auto`). */
    class?: string;
    children: Snippet;
  }

  let { title, onclose, initial, describedBy, class: className = '', children }: Props = $props();

  const uid = $props.id();
</script>

<div class="picker-backdrop" role="presentation" onclick={onclose}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    use:dialogFocus={{ onclose, initial }}
    class="picker overscroll-contain {className}"
    role="dialog"
    aria-modal="true"
    aria-labelledby="{uid}-title"
    aria-describedby={describedBy}
    tabindex="-1"
    onclick={(event) => event.stopPropagation()}
  >
    <div class="flex items-start justify-between gap-4">
      <h2 id="{uid}-title" class="font-display text-ink min-w-0 text-lg font-semibold break-words">
        {title}
      </h2>
      <button
        type="button"
        class="step flex-none"
        aria-label="Close"
        onclick={(event) => {
          releasePointerFocus(event);
          onclose();
        }}
      >
        <XIcon size={16} aria-hidden="true" />
      </button>
    </div>

    {@render children()}
  </div>
</div>
