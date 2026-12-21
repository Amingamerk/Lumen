<script lang="ts">
  import { onMount } from 'svelte';
  import { reportError, showToast } from '../lib/toast.svelte';
  import {
    SERVICE_NAMES,
    type Api,
    type Candidate,
    type ReviewItem,
    type ServiceId,
  } from '../lib/types';

  let { api }: { api: Api } = $props();

  type Target = Exclude<ServiceId, 'spotify'>;

  let items = $state<ReviewItem[]>([]);
  let loaded = $state(false);
  let openId = $state<string | null>(null);
  let query = $state('');
  let target = $state<Target>('youtube');
  let results = $state<Candidate[] | null>(null);
  let working = $state(false);

  onMount(async () => {
    try {
      items = await api.reviewList();
    } catch (error) {
      reportError('Loading matches', error);
    } finally {
      loaded = true;
    }
  });

  function open(item: ReviewItem) {
    openId = openId === item.id ? null : item.id;
    query = `${item.artist} ${item.title}`;
    results = null;
  }

  async function search() {
    if (!query.trim()) return;
    working = true;
    try {
      results = await api.searchMatches(query.trim(), target);
    } catch (error) {
      reportError('Searching', error);
    } finally {
      working = false;
    }
  }

  async function choose(item: ReviewItem, candidate: Candidate) {
    working = true;
    try {
      await api.saveMatch(item.id, candidate);
      items = items.filter((entry) => entry.id !== item.id);
      openId = null;
      results = null;
      showToast(`Matched "${item.title}" to ${SERVICE_NAMES[candidate.source]}`);
    } catch (error) {
      reportError('Saving the match', error);
    } finally {
      working = false;
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="title">Matches</h1>
    <p class="lede">Spotify tracks that need a second look: low confidence or no match.</p>
  </header>

  {#if loaded && items.length === 0}
    <p class="empty">Nothing to review.</p>
  {/if}

  <ul class="rows">
    {#each items as item (item.id)}
      <li class="card">
        <div class="card-head">
          <div class="row-text">
            <span class="row-title">{item.title}</span>
            <span class="meta">{item.artist}</span>
            {#if item.current}
              <span class="meta"
                >Now: {item.current.title} on {SERVICE_NAMES[item.current.source]}, score {item.current.score}</span
              >
            {/if}
          </div>
          <span class="pill {item.reason === 'unmatched' ? 'pill-expired' : 'pill-cooling_down'}">
            {item.reason === 'unmatched' ? 'Unmatched' : 'Low confidence'}
          </span>
        </div>
        <button
          class="btn"
          type="button"
          aria-expanded={openId === item.id}
          onclick={() => open(item)}>{openId === item.id ? 'Close' : 'Find a match'}</button
        >

        {#if openId === item.id}
          <form
            class="stack"
            onsubmit={(event) => {
              event.preventDefault();
              search();
            }}
          >
            <div class="segmented" role="group" aria-label="Search in">
              {#each ['youtube', 'soundcloud'] as const as service (service)}
                <button
                  type="button"
                  aria-pressed={target === service}
                  onclick={() => {
                    target = service;
                    results = null;
                  }}>{SERVICE_NAMES[service]}</button
                >
              {/each}
            </div>
            <label class="field">
              Search
              <input class="input" type="search" bind:value={query} />
            </label>
            <button class="btn btn-primary" type="submit" disabled={working || !query.trim()}
              >Search</button
            >
          </form>

          {#if results}
            {#if results.length === 0}
              <p class="empty">No results.</p>
            {/if}
            <ul class="rows">
              {#each results as candidate (candidate.id)}
                <li class="row">
                  <div class="row-text">
                    <span class="row-title">{candidate.title}</span>
                    <span class="meta">{candidate.artist}, {candidate.offBySec}s off</span>
                  </div>
                  <button
                    class="btn"
                    type="button"
                    disabled={working}
                    aria-label="Use {candidate.title} by {candidate.artist}"
                    onclick={() => choose(item, candidate)}>Use</button
                  >
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </li>
    {/each}
  </ul>
</div>
