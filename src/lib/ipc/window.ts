import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** The controls of the borderless main window. */
export interface WindowBridge {
  minimizeWindow(): Promise<void>;
  toggleMaximizeWindow(): Promise<void>;
  /** Closes like the system's button, so close-to-tray still applies. */
  closeWindow(): Promise<void>;
  /** Moves the window with the mouse, from a press on a drag area. */
  startWindowDrag(): Promise<void>;
  isWindowMaximized(): Promise<boolean>;
  onWindowMaximizedChanged(handler: (maximized: boolean) => void): Promise<() => void>;
  /** Enters or leaves fullscreen; the saved window place is left alone. */
  setWindowFullscreen(fullscreen: boolean): Promise<void>;
  isWindowFullscreen(): Promise<boolean>;
  onWindowFullscreenChanged(handler: (fullscreen: boolean) => void): Promise<() => void>;
}

/** Must match MAXIMIZED_CHANGED in src-tauri/src/ipc/window_controls.rs. */
const MAXIMIZED_CHANGED = 'window-maximized-changed';
/** Must match FULLSCREEN_CHANGED in src-tauri/src/ipc/window_controls.rs. */
const FULLSCREEN_CHANGED = 'window-fullscreen-changed';

export const windowBridge: WindowBridge = {
  minimizeWindow: () => invoke('minimize_window'),
  toggleMaximizeWindow: () => invoke('toggle_maximize_window'),
  closeWindow: () => invoke('close_window'),
  startWindowDrag: () => invoke('start_window_drag'),
  isWindowMaximized: () => invoke<boolean>('is_window_maximized'),
  onWindowMaximizedChanged: (handler) =>
    listen<boolean>(MAXIMIZED_CHANGED, (event) => handler(event.payload)),
  setWindowFullscreen: (fullscreen) => invoke('set_window_fullscreen', { fullscreen }),
  isWindowFullscreen: () => invoke<boolean>('is_window_fullscreen'),
  onWindowFullscreenChanged: (handler) =>
    listen<boolean>(FULLSCREEN_CHANGED, (event) => handler(event.payload)),
};
