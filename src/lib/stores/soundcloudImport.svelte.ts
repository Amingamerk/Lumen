import type { Bridge, SoundcloudImport } from '../ipc';
import { ServiceImportStore } from './serviceImport.svelte';

/** A mirror of the SoundCloud import Rust runs. The imported songs stay in Rust. */
export class SoundcloudImportStore extends ServiceImportStore<SoundcloudImport> {
  constructor(bridge: Bridge) {
    super({
      onChanged: (handler) => bridge.onSoundcloudImportChanged(handler),
      get: () => bridge.getSoundcloudImport(),
      start: () => bridge.importFromSoundcloud(),
      update: () => bridge.updateFromSoundcloud(),
      cancel: () => bridge.cancelSoundcloudImport(),
      slice: (offset, limit) => bridge.getSoundcloudSlice(offset, limit),
    });
  }
}
