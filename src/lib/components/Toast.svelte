<!-- A notice over the app: what went wrong, until it is dismissed or over. -->
<script lang="ts">
  import CheckCircleIcon from '../icons/CheckCircleIcon.svelte';
  import WarningCircleIcon from '../icons/WarningCircleIcon.svelte';
  import XIcon from '../icons/XIcon.svelte';
  import { escapeCloses } from '../dismissed.svelte';
  import type { NoticeAction } from '../stores/player.svelte';
  import Button from './ui/Button.svelte';
  import IconButton from './ui/IconButton.svelte';

  interface Props {
    message: string;
    /** A confirmation, not a failure. */
    info?: boolean;
    /** Something to press, such as Undo. */
    action?: NoticeAction;
    /** The pointer or the keyboard is on a notice with an action, or has left it. */
    onhold?: (held: boolean) => void;
    ondismiss: () => void;
  }

  let { message, info = false, action, onhold, ondismiss }: Props = $props();

  /** Holds a notice with something to press, and gives the focus back after it. */
  function hold(node: HTMLElement) {
    if (!action) return;
    let pointer = false;
    let focus = false;
    /** What had the focus before it came here. */
    let opener: Element | null = null;
    const tell = () => onhold?.(pointer || focus);
    const inside = (target: EventTarget | null) =>
      target instanceof Node && node.contains(target);
    const onpointerenter = () => {
      pointer = true;
      tell();
    };
    const onpointerleave = () => {
      pointer = false;
      tell();
    };
    const onfocusin = (event: FocusEvent) => {
      if (event.relatedTarget instanceof Element && !inside(event.relatedTarget)) {
        opener = event.relatedTarget;
      }
      focus = true;
      tell();
    };
    const letGo = () => {
      if (!node.isConnected || node.contains(document.activeElement)) return;
      focus = false;
      tell();
    };
    const onfocusout = (event: FocusEvent) => {
      if (inside(event.relatedTarget)) return;
      // To nowhere is also what being removed looks like: that is seen a moment later.
      if (event.relatedTarget === null) queueMicrotask(letGo);
      else {
        focus = false;
        tell();
      }
    };
    node.addEventListener('pointerenter', onpointerenter);
    node.addEventListener('pointerleave', onpointerleave);
    node.addEventListener('focusin', onfocusin);
    node.addEventListener('focusout', onfocusout);
    return () => {
      node.removeEventListener('pointerenter', onpointerenter);
      node.removeEventListener('pointerleave', onpointerleave);
      node.removeEventListener('focusin', onfocusin);
      node.removeEventListener('focusout', onfocusout);
      // The notice is out of the page by now, and the focus with it.
      const lost = document.activeElement === document.body || inside(document.activeElement);
      if (!focus || !lost) return;
      const back = opener?.isConnected ? (opener as HTMLElement) : document.getElementById('main');
      back?.focus();
    };
  }
</script>

<div
  class="toast"
  data-info={info ? '' : undefined}
  {@attach escapeCloses(ondismiss)}
  {@attach hold}
>
  <div class="toast-message" role={info ? 'status' : 'alert'}>
    {#if info}
      <CheckCircleIcon size={20} weight="fill" aria-hidden="true" />
    {:else}
      <WarningCircleIcon size={20} weight="fill" aria-hidden="true" />
    {/if}
    <p>{message}</p>
  </div>
  {#if action}
    <Button
      variant="ghost"
      size="sm"
      aria-keyshortcuts="Control+Z"
      title="{action.label} (Ctrl+Z)"
      onclick={() => action.run()}
    >
      {action.label}
    </Button>
  {/if}
  <IconButton label="Dismiss" size="sm" onclick={() => ondismiss()}>
    <XIcon size={16} aria-hidden="true" />
  </IconButton>
</div>
