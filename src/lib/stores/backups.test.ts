import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../testing';
import { BackupsStore, type Notices } from './backups.svelte';

function notices() {
  const said: string[] = [];
  const warned: string[] = [];
  const sink: Notices = { say: (m) => said.push(m), warn: (m) => warned.push(m) };
  return { said, warned, sink };
}

describe('backups store', () => {
  it('asks Rust for a backup and says which file it made', async () => {
    const bridge = fakeBridge();
    bridge.backupFile = 'library-20261204T101500Z.db';
    const { said, sink } = notices();
    const backups = new BackupsStore(bridge);
    await backups.connect(sink);

    await backups.backUpNow();

    expect(bridge.commands).toEqual([['backUpLibrary']]);
    expect(said).toEqual(['Backed up the library as library-20261204T101500Z.db']);
    expect(backups.busy).toBe(false);
  });

  it('gives a failed backup one warning and no confirmation', async () => {
    const bridge = fakeBridge();
    bridge.failCommands = 'the backups folder could not be used';
    const { said, warned, sink } = notices();
    const backups = new BackupsStore(bridge);
    await backups.connect(sink);

    await backups.backUpNow();

    expect(said).toEqual([]);
    expect(warned).toEqual(['The backup failed: the backups folder could not be used']);
    expect(backups.busy).toBe(false);
  });

  it('ignores a second request while one is running', async () => {
    const bridge = fakeBridge();
    let release = () => {};
    bridge.beforeReply = () => new Promise<void>((resolve) => (release = resolve));
    const backups = new BackupsStore(bridge);
    await backups.connect(notices().sink);

    const first = backups.backUpNow();
    expect(backups.busy).toBe(true);
    await backups.backUpNow();
    release();
    await first;

    expect(bridge.commands).toEqual([['backUpLibrary']]);
  });

  it('asks Rust to show the backups folder', async () => {
    const bridge = fakeBridge();
    const backups = new BackupsStore(bridge);
    await backups.connect(notices().sink);

    await backups.openFolder();

    expect(bridge.commands).toEqual([['openBackupsFolder']]);
  });

  it('warns of a backup that failed before the window was listening', async () => {
    const bridge = fakeBridge();
    bridge.backupProblem = 'the disk is full';
    const { warned, sink } = notices();

    await new BackupsStore(bridge).connect(sink);

    expect(warned).toEqual(['The backup failed: the disk is full']);
  });

  it('warns when Rust reports a failed daily backup', async () => {
    const bridge = fakeBridge();
    const { warned, sink } = notices();
    const backups = new BackupsStore(bridge);
    const disconnect = await backups.connect(sink);

    bridge.emitBackupFailed('the disk is full');

    expect(warned).toEqual(['The backup failed: the disk is full']);
    disconnect();
    bridge.emitBackupFailed('again');
    expect(warned).toHaveLength(1);
  });
});
