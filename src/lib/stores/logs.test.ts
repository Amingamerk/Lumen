import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../testing';
import { LogsStore } from './logs.svelte';

describe('logs store', () => {
  it('asks Rust to show the logs folder', async () => {
    const bridge = fakeBridge();
    const logs = new LogsStore(bridge);

    await logs.openFolder();

    expect(bridge.commands).toEqual([['openLogsFolder']]);
    expect(logs.error).toBeNull();
  });

  it('says why the folder could not be shown', async () => {
    const bridge = fakeBridge();
    bridge.failCommands = 'the logs folder could not be opened: access denied';
    const logs = new LogsStore(bridge);

    await logs.openFolder();

    expect(logs.error).toBe('the logs folder could not be opened: access denied');
    expect(logs.failedAt).toBeGreaterThan(0);
  });
});
