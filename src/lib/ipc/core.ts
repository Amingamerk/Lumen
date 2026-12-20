// The only door to Rust. Types mirror src-tauri/src/state/ and src-tauri/src/catalog/.
import { accountsBridge, type AccountsBridge } from './accounts';
import { catalogBridge, type CatalogBridge } from './catalog';
import { importsBridge, type ImportsBridge } from './imports';
import { libraryBridge, type LibraryBridge } from './library';
import { navigationBridge, type NavigationBridge } from './navigation';
import { playerBridge, type PlayerBridge } from './player';
import { systemBridge, type SystemBridge } from './system';
import { windowBridge, type WindowBridge } from './window';

export * from './types';
export * from './navigation';
export * from './catalog';
export * from './player';
export * from './library';
export * from './accounts';
export * from './imports';
export * from './system';
export * from './window';

export type Bridge = NavigationBridge &
  CatalogBridge &
  PlayerBridge &
  LibraryBridge &
  AccountsBridge &
  ImportsBridge &
  SystemBridge &
  WindowBridge;

export const tauriBridge: Bridge = {
  ...navigationBridge,
  ...catalogBridge,
  ...playerBridge,
  ...libraryBridge,
  ...accountsBridge,
  ...importsBridge,
  ...systemBridge,
  ...windowBridge,
};
