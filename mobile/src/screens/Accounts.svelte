<script lang="ts">
  import { onMount } from 'svelte';
  import StatusPill from '../lib/StatusPill.svelte';
  import { reportError, showToast } from '../lib/toast.svelte';
  import { SERVICE_NAMES, type AccountHealth, type Api, type ServiceId } from '../lib/types';

  let { api }: { api: Api } = $props();

  const FIELD: Record<ServiceId, string> = {
    youtube: 'Cookie header',
    soundcloud: 'OAuth token',
    spotify: 'sp_dc cookie',
  };

  let accounts = $state<AccountHealth[]>([]);
  let loaded = $state(false);
  let secrets = $state<Record<ServiceId, string>>({ youtube: '', soundcloud: '', spotify: '' });
  let busy = $state<ServiceId | null>(null);

  async function load() {
    try {
      accounts = await api.accounts();
    } catch (error) {
      reportError('Loading accounts', error);
    } finally {
      loaded = true;
    }
  }
  onMount(load);

  async function save(event: SubmitEvent, service: ServiceId) {
    event.preventDefault();
    const secret = secrets[service].trim();
    if (!secret) return;
    busy = service;
    try {
      await api.saveSession(service, secret);
      secrets[service] = '';
      showToast(`${SERVICE_NAMES[service]} session saved`);
      await load();
    } catch (error) {
      reportError('Saving the session', error);
    } finally {
      busy = null;
    }
  }

  async function refresh(service: ServiceId) {
    busy = service;
    try {
      await api.refreshSession(service);
      showToast(`${SERVICE_NAMES[service]} session refreshed`);
      await load();
    } catch (error) {
      reportError('Refreshing the session', error);
    } finally {
      busy = null;
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="title">Accounts</h1>
    <p class="lede">Session health for each service. Secrets are sent once and never shown again.</p>
  </header>

  {#if !loaded}
    <p class="empty">Loading...</p>
  {/if}

  <div class="stack">
    {#each accounts as account (account.service)}
      <section class="card" aria-label={SERVICE_NAMES[account.service]}>
        <div class="card-head">
          <div>
            <div class="name src-{account.service}">
              <span class="dot"></span>{SERVICE_NAMES[account.service]}
            </div>
            <div class="meta">{account.detail}</div>
          </div>
          <StatusPill status={account.status} />
        </div>
        <form class="stack" onsubmit={(event) => save(event, account.service)}>
          <label class="field">
            {FIELD[account.service]}
            <input
              class="input"
              type="password"
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
              bind:value={secrets[account.service]}
            />
          </label>
          <div class="btn-row">
            <button
              class="btn btn-primary"
              type="submit"
              disabled={busy !== null || !secrets[account.service].trim()}>Save session</button
            >
            <button
              class="btn"
              type="button"
              disabled={busy !== null}
              onclick={() => refresh(account.service)}>Refresh</button
            >
          </div>
        </form>
      </section>
    {/each}
  </div>
</div>
