// What a context menu holds, and the state of the one that is open.
import type { Component } from 'svelte';

export interface MenuItem {
  label: string;
  Icon?: Component<{ size?: number; 'aria-hidden'?: 'true' }>;
  onselect: () => void;
  disabled?: boolean;
  /** Draws a line above it. */
  separated?: boolean;
}

export interface OpenMenu {
  x: number;
  y: number;
  /** Names the menu, such as the song it is about. */
  label: string;
  items: MenuItem[];
}

/**
 * A view keeps one of these, calls `show` from `oncontextmenu` (a right click,
 * Shift+F10 or the menu key) or from a "more" button, and draws a `ContextMenu`
 * while `open` is set.
 */
export class MenuState {
  open = $state.raw<OpenMenu | null>(null);

  show(event: MouseEvent, label: string, items: MenuItem[]): void {
    event.preventDefault();
    let { clientX: x, clientY: y } = event;
    // A press from the keyboard has no pointer: open under the element.
    if (!x && !y && event.currentTarget instanceof Element) {
      const box = event.currentTarget.getBoundingClientRect();
      x = box.left;
      y = box.bottom;
    }
    this.open = { x, y, label, items };
  }

  close(): void {
    this.open = null;
  }
}
