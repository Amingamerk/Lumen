/**
 * Drops the focus a mouse click left on a button, so Space is play/pause again.
 * A button pressed from the keyboard (`detail` 0) keeps it.
 */
export function releasePointerFocus(event: MouseEvent): void {
  if (event.detail > 0) (event.currentTarget as HTMLElement).blur();
}

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export interface DialogFocus {
  onclose: () => void;
  /** What takes the focus first. The first focusable element when absent. */
  initial?: string;
  /** Whether Tab wraps inside the dialog (true for modal dialogs, false for docked views). */
  trap?: boolean;
}

/**
 * Holds the keyboard inside a dialog: the focus goes in, Tab and Shift+Tab
 * wrap around, Escape closes it, and the focus returns to what opened it.
 */
export function dialogFocus(node: HTMLElement, options: DialogFocus) {
  let current = options;
  const opener = document.activeElement;
  (node.querySelector<HTMLElement>(current.initial ?? FOCUSABLE) ?? node).focus();

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      if (event.defaultPrevented || event.isComposing) return;
      // Let an open popup menu handle Escape and restore focus to its trigger.
      if (event.target instanceof Element && event.target.closest('[role="menu"]')) return;
      event.stopPropagation();
      current.onclose();
      return;
    }
    if (event.key !== 'Tab' || current.trap === false) return;
    const items = [...node.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (items.length === 0) {
      event.preventDefault();
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || !node.contains(active) || active === node)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (active === last || !node.contains(active) || active === node)) {
      event.preventDefault();
      first.focus();
    }
  }
  // On the document, so the keys still work when the focused button disables
  // itself and the focus falls to the body.
  document.addEventListener('keydown', onkeydown, true);

  return {
    update(next: DialogFocus) {
      current = next;
    },
    destroy() {
      document.removeEventListener('keydown', onkeydown, true);
      const back =
        opener instanceof HTMLElement && opener !== document.body && opener.isConnected
          ? opener
          : document.getElementById('main');
      back?.focus();
    },
  };
}
