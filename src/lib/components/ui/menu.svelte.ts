// What a context menu holds, and the state of the one that is open.
import type { Component } from 'svelte';

export interface MenuItem {
  label: string;
  Icon?: Component<{ size?: number; weight?: 'regular'; 'aria-hidden'?: 'true' }>;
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

  show(event: MouseEvent | KeyboardEvent | Event, label: string, items: MenuItem[] | (() => MenuItem[])): void {
    if (typeof event.preventDefault === 'function') {
      event.preventDefault();
    }
    const resolvedItems = typeof items === 'function' ? items() : items;
    // A menu with nothing in it is not worth opening.
    if (resolvedItems.length === 0) return;
    let x = (event as MouseEvent).clientX ?? 0;
    let y = (event as MouseEvent).clientY ?? 0;
    // A press from the keyboard has no pointer: open under the element.
    if (!x && !y && event.currentTarget instanceof Element) {
      const box = event.currentTarget.getBoundingClientRect();
      x = box.left;
      y = box.bottom;
    }
    this.open = { x, y, label, items: resolvedItems };
  }

  handler(label: string, items: MenuItem[] | (() => MenuItem[])) {
    return {
      oncontextmenu: (event: MouseEvent) => this.show(event, label, items),
      onkeydown: (event: KeyboardEvent) => {
        if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
          this.show(event, label, items);
        }
      },
    };
  }

  close(): void {
    this.open = null;
  }
}
