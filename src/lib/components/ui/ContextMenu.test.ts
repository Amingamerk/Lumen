import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ContextMenu from './ContextMenu.svelte';
import { MenuState } from './menu.svelte';

const items = () => [
  { label: 'Play next', onselect: vi.fn() },
  { label: 'Add to queue', onselect: vi.fn(), disabled: true },
  { label: 'Start radio', onselect: vi.fn(), separated: true },
];

function open() {
  const opener = document.createElement('button');
  document.body.append(opener);
  opener.focus();
  const onclose = vi.fn();
  const menu = items();
  render(ContextMenu, { x: 10, y: 20, label: 'Harbor Lights', items: menu, onclose });
  return { opener, onclose, menu };
}

const item = (name: string) => screen.getByRole<HTMLButtonElement>('menuitem', { name });
const press = (key: string) => fireEvent.keyDown(document.activeElement as Element, { key });

afterEach(() => document.body.replaceChildren());

describe('ContextMenu', () => {
  it('lists its items in a named menu and takes the focus', () => {
    open();

    expect(screen.getByRole('menu', { name: 'Harbor Lights' })).toBeTruthy();
    expect(screen.getAllByRole('menuitem')).toHaveLength(3);
    expect(screen.getByRole('separator')).toBeTruthy();
    expect(item('Add to queue').disabled).toBe(true);
    expect(document.activeElement).toBe(item('Play next'));
  });

  it('moves with the arrows, Home and End, past what is disabled', async () => {
    open();

    await press('ArrowDown');
    expect(document.activeElement).toBe(item('Start radio'));
    await press('ArrowDown');
    expect(document.activeElement).toBe(item('Play next'));
    await press('ArrowUp');
    expect(document.activeElement).toBe(item('Start radio'));
    await press('Home');
    expect(document.activeElement).toBe(item('Play next'));
    await press('End');
    expect(document.activeElement).toBe(item('Start radio'));
  });

  it.each(['Escape', 'Tab'])('closes on %s and gives the focus back', async (key) => {
    const { opener, onclose } = open();

    // Kept from the page, so the app's shortcuts do not see it.
    expect(await press(key)).toBe(false);

    expect(onclose).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(opener);
  });

  it('runs the chosen item after closing', async () => {
    const { menu, onclose, opener } = open();

    await fireEvent.click(item('Start radio'));

    expect(onclose).toHaveBeenCalledOnce();
    expect(menu[2].onselect).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(opener);
  });

  it('closes on a press outside it, and not on one inside', async () => {
    const { onclose } = open();

    await fireEvent.pointerDown(item('Play next'));
    expect(onclose).not.toHaveBeenCalled();
    await fireEvent.pointerDown(document.body);

    expect(onclose).toHaveBeenCalledOnce();
  });
});

describe('MenuState', () => {
  const item = { label: 'Play', onselect: () => {} };

  function ask(init: MouseEventInit) {
    const target = document.createElement('div');
    target.getBoundingClientRect = () => ({ left: 40, bottom: 90 }) as DOMRect;
    const state = new MenuState();
    target.addEventListener('contextmenu', (event) => state.show(event, 'Row', [item]));
    const event = new MouseEvent('contextmenu', { ...init, cancelable: true });
    target.dispatchEvent(event);
    return { state, event };
  }

  it('opens at the pointer instead of the browser menu, and closes', () => {
    const { state, event } = ask({ clientX: 120, clientY: 60 });

    expect(event.defaultPrevented).toBe(true);
    expect(state.open).toEqual({ x: 120, y: 60, label: 'Row', items: [item] });
    state.close();
    expect(state.open).toBeNull();
  });

  it('opens under the element when the keyboard asked', () => {
    const { state } = ask({});

    expect(state.open).toMatchObject({ x: 40, y: 90 });
  });
});
