import '@fontsource-variable/bricolage-grotesque/opsz.css';
import '@fontsource-variable/figtree/wght.css';
import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';

const target = document.getElementById('app');
if (!target) throw new Error('index.html has no #app element');

// Vite replaces the mode at build time, so a normal build drops the preview.
if (import.meta.env.MODE === 'preview-ui') {
  const { mountPreview } = await import('./preview/main');
  mountPreview(target);
} else {
  mount(App, { target });
}
