import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { svelteTesting } from '@testing-library/svelte/vite';
import { defineConfig } from 'vitest/config';

// Pure-TS tests (no DOM, no Svelte) run in node: jsdom boot costs seconds per file.
const NODE_TESTS = [
  'src/lib/art.test.ts',
  'src/lib/errors.test.ts',
  'src/lib/format.test.ts',
  'src/lib/ipc.test.ts',
  'src/lib/latest.test.ts',
  'src/lib/libraryItems.test.ts',
  'src/lib/loading.test.ts',
  'src/lib/playback.test.ts',
  'src/lib/radio.test.ts',
  'src/lib/reorder.test.ts',
  'src/lib/sources.test.ts',
  'src/lib/virtual.test.ts',
  'src/preview/bridge.test.ts',
  'mobile/src/lib/api.test.ts',
];

const setupFiles = ['src/test-setup.ts'];

export default defineConfig({
  plugins: [tailwindcss(), svelte(), svelteTesting()],
  clearScreen: false,
  server: {
    // Must match devUrl in src-tauri/tauri.conf.json.
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    // WebView2 is evergreen Chromium; no legacy transforms needed.
    target: 'chrome120',
    // Fonts must stay files: the CSP only allows `font-src 'self'`, not data: URIs.
    assetsInlineLimit: 0,
  },
  test: {
    // Only the app's tests; .claude/hooks has its own node:test suite.
    projects: [
      {
        extends: true,
        test: {
          name: 'node',
          environment: 'node',
          include: NODE_TESTS,
          setupFiles,
        },
      },
      {
        extends: true,
        test: {
          name: 'jsdom',
          environment: 'jsdom',
          include: ['src/**/*.test.ts', 'mobile/src/**/*.test.ts'],
          exclude: NODE_TESTS,
          setupFiles,
        },
      },
    ],
  },
});
