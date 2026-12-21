import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

// The thin mobile web UI for lumen-server. Its own build, so the desktop `dist/` stays untouched.
export default defineConfig({
  root: import.meta.dirname,
  plugins: [tailwindcss(), svelte()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'safari15',
    assetsInlineLimit: 0,
  },
  server: {
    port: 1422,
    strictPort: true,
    // lumen-server owns /api in production; point the dev server at it with LUMEN_SERVER_URL.
    proxy: process.env.LUMEN_SERVER_URL
      ? { '/api': { target: process.env.LUMEN_SERVER_URL, changeOrigin: true } }
      : undefined,
  },
});
