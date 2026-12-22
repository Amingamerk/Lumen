import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Route =
  | { view: 'home' }
  | { view: 'discover' }
  | { view: 'search' }
  | { view: 'library' }
  | { view: 'settings' }
  | { view: 'playlist'; id: string }
  /** The page a search hit opened. */
  | { view: 'hit'; id: string };

export interface NavigationState {
  route: Route;
  queueOpen: boolean;
  /** Whether there is an earlier place to go back to. */
  canGoBack: boolean;
  canGoForward: boolean;
  /** Names this place in the history; back and forward bring it again. */
  entry: number;
  revision: number;
}

/** How wide the side panels are, in CSS pixels. Mirrors src-tauri/src/library/panels.rs. */
export interface PanelWidths {
  left: number;
  right: number;
}

export interface AppSnapshot {
  navigation: NavigationState;
}

export interface NavigationBridge {
  /** Whether the library panel is a rail of icons. */
  getSidebarCollapsed(): Promise<boolean>;
  setSidebarCollapsed(collapsed: boolean): Promise<boolean>;
  getAppState(): Promise<AppSnapshot>;
  navigate(route: Route): Promise<void>;
  // Rust keeps the route history; the new route arrives as a navigation event.
  goBack(): Promise<void>;
  goForward(): Promise<void>;
  getPanelWidths(): Promise<PanelWidths>;
  /** Answers with the widths Rust kept, brought inside each panel's range. */
  setPanelWidths(widths: PanelWidths): Promise<PanelWidths>;
  /** Resolves with a function that stops listening. */
  onNavigationChanged(handler: (navigation: NavigationState) => void): Promise<() => void>;
}

/** Must match NAVIGATION_CHANGED in src-tauri/src/ipc/mod.rs. */
const NAVIGATION_CHANGED = 'navigation-changed';

export const navigationBridge: NavigationBridge = {
  getAppState: () => invoke<AppSnapshot>('get_app_state'),
  navigate: (route) => invoke('navigate', { route }),
  goBack: () => invoke('go_back'),
  goForward: () => invoke('go_forward'),
  getPanelWidths: () => invoke<PanelWidths>('get_panel_widths'),
  setPanelWidths: (widths) => invoke<PanelWidths>('set_panel_widths', { widths }),
  getSidebarCollapsed: () => invoke<boolean>('get_sidebar_collapsed'),
  setSidebarCollapsed: (collapsed) => invoke<boolean>('set_sidebar_collapsed', { collapsed }),
  onNavigationChanged: (handler) =>
    listen<NavigationState>(NAVIGATION_CHANGED, (event) => handler(event.payload)),
};
