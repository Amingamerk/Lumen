<script lang="ts">
  import ToastRegion from './lib/ToastRegion.svelte';
  import type { Api } from './lib/types';
  import Accounts from './screens/Accounts.svelte';
  import Home from './screens/Home.svelte';
  import Library from './screens/Library.svelte';
  import Review from './screens/Review.svelte';

  let { api }: { api: Api } = $props();

  const TABS = [
    { id: 'home', label: 'Radio', icon: 'M4 12a8 8 0 0 1 16 0M7.5 12a4.5 4.5 0 0 1 9 0M12 12v8' },
    { id: 'review', label: 'Matches', icon: 'M5 12l4 4 10-10' },
    { id: 'library', label: 'Library', icon: 'M5 4v16M10 4v16M15 6l4 14' },
    { id: 'accounts', label: 'Accounts', icon: 'M12 8a3 3 0 1 0 0 .01M5 20a7 7 0 0 1 14 0' },
  ] as const;

  let tab = $state<(typeof TABS)[number]['id']>('home');
</script>

<div class="shell">
  <main class="main" id="main">
    {#if tab === 'home'}
      <Home {api} />
    {:else if tab === 'review'}
      <Review {api} />
    {:else if tab === 'library'}
      <Library {api} />
    {:else}
      <Accounts {api} />
    {/if}
  </main>
  <ToastRegion />
  <nav class="tabs" aria-label="Sections">
    {#each TABS as item (item.id)}
      <button
        type="button"
        class="tab"
        aria-current={tab === item.id ? 'page' : undefined}
        onclick={() => (tab = item.id)}
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d={item.icon} />
        </svg>
        {item.label}
      </button>
    {/each}
  </nav>
</div>
