<script lang="ts">
  import { onMount } from 'svelte';
  import { reportError, showToast } from '../lib/toast.svelte';
  import { DEFAULT_RADIO_PLAYLIST, type Api, type HomeRow, type Track } from '../lib/types';

  let { api }: { api: Api } = $props();

  let rows = $state<HomeRow[]>([]);
  let loaded = $state(false);
  let playlist = $state(DEFAULT_RADIO_PLAYLIST);
  let starting = $state<string | null>(null);

  onMount(async () => {
    try {
      rows = await api.home();
    } catch (error) {
      reportError('Loading Home', error);
    } finally {
      loaded = true;
    }
  });

  async function start(track: Track) {
    const name = playlist.trim() || DEFAULT_RADIO_PLAYLIST;
    starting = track.id;
    try {
      const result = await api.startRadio(track.id, name);
      showToast(`Radio from "${track.title}" saved to "${result.playlist}" (${result.added} tracks)`);
    } catch (error) {
      reportError('Starting radio', error);
    } finally {
      starting = null;
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="title">Radio</h1>
    <p class="lede">Start a radio from any track. It lands in a playlist your music app can play.</p>
  </header>

  <label class="field">
    Save radio to playlist
    <input class="input" type="text" bind:value={playlist} autocomplete="off" />
  </label>

  {#if loaded && rows.length === 0}
    <p class="empty">No recommendations yet. Play some music first.</p>
  {/if}

  {#each rows as row (row.id)}
    <section aria-labelledby="row-{row.id}">
      <h2 class="section" id="row-{row.id}">{row.title}</h2>
      <ul class="rows">
        {#each row.tracks as track (track.id)}
          <li class="row">
            <div class="row-text">
              <span class="row-title">{track.title}</span>
              <span class="meta src-{track.source}"><span class="dot"></span>{track.artist}</span>
            </div>
            <button
              class="btn"
              type="button"
              disabled={starting !== null}
              aria-label="Start radio from {track.title}"
              onclick={() => start(track)}>{starting === track.id ? 'Starting' : 'Start radio'}</button
            >
          </li>
        {/each}
      </ul>
    </section>
  {/each}
</div>
