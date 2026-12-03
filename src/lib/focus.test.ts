import { afterEach, describe, expect, it, vi } from 'vitest';
import { dialogFocus, releasePointerFocus } from './focus';

afterEach(() => {
  document.body.innerHTML = '';
});

describe('releasePointerFocus', () => {
  it('blurs a button pressed with the mouse (detail above zero)', () => {
    document.body.innerHTML = '<button id="button">Press</button>';
    const button = document.getElementById('button') as HTMLElement;
    button.focus();
    expect(document.activeElement).toBe(button);

    button.addEventListener(
      'mousedown',
      (event) => releasePointerFocus(event as MouseEvent),
      { once: true },
    );
    button.dispatchEvent(new MouseEvent('mousedown', { detail: 1 }));

    expect(document.activeElement).not.toBe(button);
    expect(document.activeElement).toBe(document.body);
  });

  it('keeps the focus on a button pressed from the keyboard (detail zero)', () => {
    document.body.innerHTML = '<button id="button">Press</button>';
    const button = document.getElementById('button') as HTMLElement;
    button.focus();

    button.addEventListener(
      'mousedown',
      (event) => releasePointerFocus(event as MouseEvent),
      { once: true },
    );
    button.dispatchEvent(new MouseEvent('mousedown', { detail: 0 }));

    expect(document.activeElement).toBe(button);
  });

  it('keeps the focus when no detail is given at all', () => {
    document.body.innerHTML = '<button id="button">Press</button>';
    const button = document.getElementById('button') as HTMLElement;
    button.focus();

    button.addEventListener(
      'mousedown',
      (event) => releasePointerFocus(event as MouseEvent),
      { once: true },
    );
    button.dispatchEvent(new MouseEvent('mousedown'));

    expect(document.activeElement).toBe(button);
  });
});

describe('dialogFocus', () => {
  function open(markup: string, options: Partial<Parameters<typeof dialogFocus>[1]> = {}) {
    document.body.innerHTML = markup;
    const node = document.body.firstElementChild as HTMLElement;
    return { node, api: dialogFocus(node, { onclose: () => {}, ...options }) };
  }

  it('focuses the first focusable element inside the dialog', () => {
    const { api } = open(
      '<div id="dialog"><button id="first">First</button><button id="second">Second</button></div>',
    );
    expect(document.activeElement).toBe(document.getElementById('first'));
    api.destroy();
  });

  it('focuses the initial element when one is named', () => {
    const { api } = open(
      '<div id="dialog"><button id="first">First</button><button id="second">Second</button></div>',
      { initial: '#second' },
    );
    expect(document.activeElement).toBe(document.getElementById('second'));
    api.destroy();
  });

  it('focuses the dialog node itself when nothing focusable matches and the node is focusable', () => {
    const { node, api } = open('<div id="dialog" tabindex="-1">Just text</div>');
    expect(document.activeElement).toBe(node);
    api.destroy();
  });

  it('wraps Tab from the last item back to the first', () => {
    const { api } = open(
      '<div id="dialog"><button id="first">First</button><button id="second">Second</button></div>',
    );
    const second = document.getElementById('second') as HTMLElement;
    const first = document.getElementById('first') as HTMLElement;
    second.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' }));
    expect(document.activeElement).toBe(first);
    api.destroy();
  });

  it('wraps Shift+Tab from the first item to the last', () => {
    const { api } = open(
      '<div id="dialog"><button id="first">First</button><button id="second">Second</button></div>',
    );
    const first = document.getElementById('first') as HTMLElement;
    const second = document.getElementById('second') as HTMLElement;
    first.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true }));
    expect(document.activeElement).toBe(second);
    api.destroy();
  });

  it('moves to the first item when Tab is pressed outside the dialog', () => {
    const { api } = open('<div id="dialog"><button id="first">First</button></div>');
    document.body.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' }));
    expect(document.activeElement).toBe(document.getElementById('first'));
    api.destroy();
  });

  it('moves to the last item when Shift+Tab is pressed outside the dialog', () => {
    const { api } = open(
      '<div id="dialog"><button id="first">First</button><button id="second">Second</button></div>',
    );
    document.body.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true }));
    expect(document.activeElement).toBe(document.getElementById('second'));
    api.destroy();
  });

  it('prevents Tab and moves nothing when the dialog has no focusable items', () => {
    const { node, api } = open('<div id="dialog" tabindex="-1">Just text</div>');
    node.focus();
    const event = new KeyboardEvent('keydown', { key: 'Tab', cancelable: true });
    document.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(node);
    api.destroy();
  });

  it('closes on Escape, stops propagation, and reports nothing for other keys', () => {
    const closed = vi.fn();
    const bubbled = vi.fn();
    document.body.addEventListener('keydown', bubbled);
    const { node, api } = open('<div id="dialog"><button id="first">First</button></div>', {
      onclose: closed,
    });
    const escape = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true });
    node.dispatchEvent(escape);
    expect(closed).toHaveBeenCalledTimes(1);
    expect(bubbled).not.toHaveBeenCalled();

    const ignored = new KeyboardEvent('keydown', { key: 'Enter', cancelable: true, bubbles: true });
    node.dispatchEvent(ignored);
    expect(closed).toHaveBeenCalledTimes(1);
    expect(bubbled).toHaveBeenCalledTimes(1);
    document.body.removeEventListener('keydown', bubbled);
    api.destroy();
  });

  it('does not close when Escape is default-prevented or composition is ongoing', () => {
    const closed = vi.fn();
    const { api } = open('<div id="dialog"><button id="first">First</button></div>', {
      onclose: closed,
    });

    const prevented = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    prevented.preventDefault();
    document.dispatchEvent(prevented);
    expect(closed).not.toHaveBeenCalled();

    const composing = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true });
    Object.defineProperty(composing, 'isComposing', { value: true });
    document.dispatchEvent(composing);
    expect(closed).not.toHaveBeenCalled();

    api.destroy();
  });

  it('removes its listener on destroy', () => {
    const closed = vi.fn();
    const { api } = open('<div id="dialog"><button id="first">First</button></div>', {
      onclose: closed,
    });
    api.destroy();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));
    expect(closed).not.toHaveBeenCalled();
  });

  it('returns the focus to the element that opened the dialog', () => {
    document.body.innerHTML =
      '<button id="opener">Opener</button><div id="dialog"><button id="first">First</button></div>';
    const opener = document.getElementById('opener') as HTMLElement;
    const dialog = document.getElementById('dialog') as HTMLElement;
    opener.focus();
    const api = dialogFocus(dialog, { onclose: () => {} });
    (document.getElementById('first') as HTMLElement).focus();
    api.destroy();
    expect(document.activeElement).toBe(opener);
  });

  it('falls back to #main when the opener cannot take the focus', () => {
    document.body.innerHTML =
      '<div id="main" tabindex="-1">Main</div><div id="dialog"><button id="first">First</button></div>';
    const dialog = document.getElementById('dialog') as HTMLElement;
    const api = dialogFocus(dialog, { onclose: () => {} });
    api.destroy();
    expect(document.activeElement).toBe(document.getElementById('main'));
  });

  it('does not throw when neither the opener nor #main can take the focus', () => {
    document.body.innerHTML = '<div id="dialog"><button id="first">First</button></div>';
    const dialog = document.getElementById('dialog') as HTMLElement;
    const api = dialogFocus(dialog, { onclose: () => {} });
    expect(() => api.destroy()).not.toThrow();
  });

  it('lets update replace the close handler', () => {
    const first = vi.fn();
    const second = vi.fn();
    const { api } = open('<div id="dialog"><button id="first">First</button></div>', {
      onclose: first,
    });
    api.update({ onclose: second });
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);
    api.destroy();
  });
});
