<script lang="ts">
  import { onMount } from 'svelte';
  import { reportError, showToast } from '../lib/toast.svelte';
  import { SERVICE_NAMES, SERVICES, type Api, type LibraryStatus, type ServiceId } from '../lib/types';

  let { api }: { api: Api } = $props();

  let status = $state<LibraryStatus | null>(null);
  let busy = $state(false);

  async function load() {
    try {
      status = await api.libraryStatus();
    } catch (error) {
      reportError('Loading the library', error);
    }
  }
  onMount(load);

  async function update(service: ServiceId) {
    busy = true;
    try {
      await api.runUpdate(service);
      showToast(`${SERVICE_NAMES[service]} update started`);
      await load();
    } catch (error) {
      reportError('Starting the update', error);
    } finally {
      busy = false;
    }
  }

  async function backup() {
    busy = true;
    try {
      const result = await api.backup();
      showToast(`Backup written at ${result.at}`);
      await load();
    } catch (error) {
      reportError('Backing up', error);
    } finally {
      busy = false;
    }
  }

  const percent = $derived(
    status && status.queue.total > 0
      ? Math.round((status.queue.done / status.queue.total) * 100)
      : 0,
  );
</script>

<div class="page">
  <header>
    <h1 class="title">Library</h1>
    <p class="lede">Refresh your services and keep a copy of the database.</p>
  </header>

  {#if status}
    <section class="card" aria-labelledby="queue-title">
      <div class="card-head">
        <h2 class="section" id="queue-title">Matching queue</h2>
        <span class="meta">{status.queue.done} of {status.queue.total}</span>
      </div>
      <div
        class="bar"
        role="progressbar"
        aria-labelledby="queue-title"
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={percent}
      >
        <span style="width: {percent}%"></span>
      </div>
    </section>

    <section>
      <h2 class="section">Library updates</h2>
      <ul class="rows">
        {#each SERVICES as service (service)}
          {@const entry = status.updates[service]}
          <li class="row">
            <div class="row-text">
              <span class="row-title src-{service}"
                ><span class="dot"></span>{SERVICE_NAMES[service]}</span
              >
              <span class="meta"
                >{entry.state === 'running'
                  ? 'Updating now'
                  : entry.lastRun
                    ? `Last run ${entry.lastRun}`
                    : 'Never run'}</span
              >
            </div>
            <button
              class="btn"
              type="button"
              disabled={busy || entry.state === 'running'}
              aria-label="Update {SERVICE_NAMES[service]}"
              onclick={() => update(service)}>Update</button
            >
          </li>
        {/each}
      </ul>
    </section>

    <section class="card" aria-labelledby="backup-title">
      <h2 class="section" id="backup-title">Backup</h2>
      <span class="meta">{status.lastBackup ? `Last backup ${status.lastBackup}` : 'No backup yet'}</span>
      <button class="btn btn-primary" type="button" disabled={busy} onclick={backup}
        >Back up now</button
      >
    </section>
  {:else}
    <p class="empty">Loading...</p>
  {/if}
</div>
