import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { PanelSide } from '../stores/panels.svelte';
import PanelResizer from './PanelResizer.svelte';

function open(side: PanelSide = 'left', width = 300) {
  const onresize = vi.fn();
  const oncommit = vi.fn();
  render(PanelResizer, { side, width, label: 'Resize it', onresize, oncommit });
  return { handle: screen.getByRole('separator', { name: 'Resize it' }), onresize, oncommit };
}

/** jsdom's pointer events carry no button or position, so a mouse event stands in. */
function pointer(target: Element, type: string, init: MouseEventInit = {}) {
  return fireEvent(target, new MouseEvent(type, { bubbles: true, cancelable: true, ...init }));
}

describe('PanelResizer', () => {
  it('says its width and range, and can take the focus', () => {
    const { handle } = open('left', 300);

    expect(handle.tabIndex).toBe(0);
    expect(
      ['valuenow', 'valuemin', 'valuemax'].map((name) => handle.getAttribute(`aria-${name}`)),
    ).toEqual(['300', '220', '420']);
  });

  it.each([
    ['left', 340],
    ['right', 260],
  ] as const)('drags the %s panel the right way and keeps it once', async (side, width) => {
    const { handle, onresize, oncommit } = open(side);

    await pointer(handle, 'pointerdown', { button: 0, clientX: 500 });
    await pointer(handle, 'pointermove', { clientX: 540 });
    expect(oncommit).not.toHaveBeenCalled();
    await pointer(handle, 'pointerup');
    await pointer(handle, 'pointermove', { clientX: 700 });

    expect(onresize.mock.calls).toEqual([[width]]);
    expect(oncommit).toHaveBeenCalledOnce();
  });

  it.each([
    ['left', 'ArrowRight', 316],
    ['left', 'ArrowLeft', 284],
    ['right', 'ArrowLeft', 316],
    ['left', 'Home', 220],
    ['right', 'End', 480],
  ] as const)('moves the %s panel with %s', async (side, key, width) => {
    const { handle, onresize, oncommit } = open(side);

    expect(await fireEvent.keyDown(handle, { key })).toBe(false);
    await fireEvent.keyUp(handle, { key });

    expect(onresize.mock.calls).toEqual([[width]]);
    expect(oncommit).toHaveBeenCalledOnce();
  });

  it('leaves other keys alone', async () => {
    const { handle, onresize, oncommit } = open();

    expect(await fireEvent.keyDown(handle, { key: 'a' })).toBe(true);
    expect(await fireEvent.keyDown(handle, { key: 'ArrowRight', shiftKey: true })).toBe(true);
    await fireEvent.keyUp(handle, { key: 'a' });

    expect(onresize).not.toHaveBeenCalled();
    expect(oncommit).not.toHaveBeenCalled();
  });

  it('goes back to the starting width on a double click', async () => {
    const { handle, onresize, oncommit } = open('right', 400);

    await fireEvent.dblClick(handle);

    expect(onresize).toHaveBeenCalledWith(320);
    expect(oncommit).toHaveBeenCalledOnce();
  });
});
