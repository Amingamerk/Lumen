import js from '@eslint/js';
import svelte from 'eslint-plugin-svelte';
import { defineConfig, globalIgnores } from 'eslint/config';
import globals from 'globals';
import ts from 'typescript-eslint';
import svelteConfig from './svelte.config.js';

export default defineConfig(
  // Skip build output (Tauri generates JS under target/); .claude and claude have local notes/tests.
  globalIgnores(['dist/', 'src-tauri/', 'target/', '.claude/', 'claude/']),
  js.configs.recommended,
  ts.configs.strict,
  svelte.configs.recommended,
  { languageOptions: { globals: globals.browser } },
  { files: ['scripts/**/*.mjs'], languageOptions: { globals: globals.node } },
  {
    files: ['**/*.svelte', '**/*.svelte.ts'],
    languageOptions: {
      parserOptions: { parser: ts.parser, svelteConfig, extraFileExtensions: ['.svelte'] },
    },
  },
  {
    // phosphor-svelte's own icons carry all six weights each; use src/lib/icons.
    files: ['src/**/*.{ts,svelte}'],
    ignores: ['src/**/*.test.ts'],
    rules: {
      'no-restricted-imports': ['error', { patterns: ['phosphor-svelte', 'phosphor-svelte/*'] }],
    },
  },
  {
    files: ['src/**/*.{ts,svelte}'],
    rules: {
      // Rust pushes state changes; the UI never polls.
      'no-restricted-globals': ['error', 'setInterval', 'fetch', 'XMLHttpRequest', 'WebSocket'],
      'no-restricted-properties': [
        'error',
        { object: 'window', property: 'setInterval', message: 'Rust pushes state changes; the UI never polls.' },
        { object: 'window', property: 'fetch', message: 'Network requests go through Rust IPC.' },
        { object: 'window', property: 'XMLHttpRequest', message: 'Network requests go through Rust IPC.' },
        { object: 'window', property: 'WebSocket', message: 'Network requests go through Rust IPC.' },
        { object: 'globalThis', property: 'setInterval', message: 'Rust pushes state changes; the UI never polls.' },
        { object: 'globalThis', property: 'fetch', message: 'Network requests go through Rust IPC.' },
        { object: 'globalThis', property: 'XMLHttpRequest', message: 'Network requests go through Rust IPC.' },
        { object: 'globalThis', property: 'WebSocket', message: 'Network requests go through Rust IPC.' },
      ],
    },
  },
);
