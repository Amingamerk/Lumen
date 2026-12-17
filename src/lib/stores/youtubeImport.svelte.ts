import type { Bridge, YoutubeImport } from '../ipc';
import { ServiceImportStore } from './serviceImport.svelte';

/** A mirror of the YouTube Music import Rust runs. The imported songs stay in Rust. */
export class YoutubeImportStore extends ServiceImportStore<YoutubeImport> {
  constructor(bridge: Bridge) {
    super({
      onChanged: (handler) => bridge.onYoutubeImportChanged(handler),
      get: () => bridge.getYoutubeImport(),
      start: () => bridge.importFromYoutube(),
      update: () => bridge.updateFromYoutube(),
      cancel: () => bridge.cancelYoutubeImport(),
      slice: (offset, limit) => bridge.getYoutubeSlice(offset, limit),
    });
  }
}
