import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { WindowControlsStore } from '../stores/windowControls.svelte';
import { fakeBridge } from '../testing';
import WindowControls from './WindowControls.svelte';

async function show() {
  const bridge = fakeBridge();
  const controls = new WindowControlsStore(bridge);
  await controls.connect();
  render(WindowControls, { controls });
  return bridge;
}

/** A press on an element made for the test, as on the app's own chrome. */
function press(html: string, selector: string, detail = 1) {
  const host = document.createElement('div');
  host.innerHTML = html;
  document.body.append(host);
  fireEvent.mouseDown(host.querySelector(selector) as Element, { button: 0, detail });
  host.remove();
}

describe('WindowControls', () => {
  it('asks Rust to minimize, maximize and close', async () => {
    const bridge = await show();
    await fireEvent.click(screen.getByRole('button', { name: 'Minimize' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Maximize' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(bridge.commands.map(([name]) => name)).toEqual([
      'minimizeWindow',
      'toggleMaximizeWindow',
      'closeWindow',
    ]);
  });

  it('offers Restore once Rust says the window is maximized', async () => {
    const bridge = await show();
    bridge.emitWindowMaximized(true);
    expect(await screen.findByRole('button', { name: 'Restore' })).toBeTruthy();
  });

  it('drags on a press and maximizes on a double press', async () => {
    const bridge = await show();
    press('<div data-titlebar><span></span></div>', 'span');
    press('<div data-titlebar></div>', 'div[data-titlebar]', 2);
    expect(bridge.commands.map(([name]) => name)).toEqual([
      'startWindowDrag',
      'toggleMaximizeWindow',
    ]);
  });

  it('leaves controls and content to themselves', async () => {
    const bridge = await show();
    press('<div data-titlebar><button></button></div>', 'button');
    press('<div data-titlebar><form><svg></svg></form></div>', 'svg');
    press('<div data-titlebar="self"><p></p></div>', 'p');
    press('<div><p></p></div>', 'p');
    expect(bridge.commands).toEqual([]);
  });
});
