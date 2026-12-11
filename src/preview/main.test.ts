import { render, screen } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from '../App.svelte';
import { LogsStore } from '../lib/stores/logs.svelte';
import { appStores } from '../lib/testing/stores';
import { previewBridge } from './bridge';

describe('UI preview', () => {
  it('shows the app with the sample library and the playing song', async () => {
    const bridge = previewBridge();
    try {
      render(App, { ...appStores(bridge), logs: new LogsStore(bridge) });
      expect(await screen.findAllByText('Night shift')).not.toHaveLength(0);
      const playing = (await bridge.getPlayerState()).current?.track.title;
      expect(playing).toBeTruthy();
      expect(await screen.findAllByText(playing ?? '')).not.toHaveLength(0);
    } finally {
      bridge.dispose();
    }
  });
});
