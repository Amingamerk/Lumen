import { cleanup, render, screen } from '@testing-library/svelte';
import { fireEvent } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { fakeBridge } from './lib/testing';
import { appStores } from './lib/testing/stores';

afterEach(cleanup);

function start(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  return bridge;
}

const notice = () => screen.queryByRole('status', { name: 'Update available' });

describe('update notice', () => {
  it('stays away while there is no newer release', async () => {
    const bridge = start();

    await expect.poll(() => bridge.calls).toContain('getAvailableUpdate');
    expect(notice()).toBeNull();
  });

  it('shows a release Rust found before the window was listening', async () => {
    const bridge = fakeBridge();
    bridge.availableUpdate = { version: '1.1.0' };
    start(bridge);

    await expect.poll(notice).not.toBeNull();
    expect(notice()?.textContent).toContain('Lumen 1.1.0 is available');
  });

  it('appears when Rust finds one, and opens its page through Rust', async () => {
    const bridge = start();
    await expect.poll(() => bridge.calls).toContain('onUpdateAvailable');

    bridge.emitUpdateAvailable({ version: '1.2.0' });
    await fireEvent.click(await screen.findByRole('button', { name: 'View release' }));

    expect(bridge.commands).toContainEqual(['openReleasePage']);
  });

  it('goes when dismissed', async () => {
    const bridge = fakeBridge();
    bridge.availableUpdate = { version: '1.1.0' };
    start(bridge);

    await fireEvent.click(await screen.findByRole('button', { name: 'Dismiss update notice' }));

    expect(notice()).toBeNull();
  });
});
