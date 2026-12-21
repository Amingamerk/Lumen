<!-- Where the Spotify import stands, and the buttons that start, resume or cancel it. -->
<script lang="ts">
  import { releasePointerFocus } from '../focus';
  import { formatClock, formatNumber } from '../format';
  import { updateStep } from '../libraryUpdate';
  import type { SpotifyStore } from '../stores/spotify.svelte';
  import ListChecksIcon from 'phosphor-svelte/lib/ListChecksIcon';
  import SignOutIcon from 'phosphor-svelte/lib/SignOutIcon';
  import type { MenuItem } from './ui/menu.svelte';
  import ConnectNoticeDialog from './ConnectNoticeDialog.svelte';
  import UpdateActions from './UpdateActions.svelte';

  interface Props {
    spotify: SpotifyStore;
    /** Whether to say how far matching has come. */
    showMatching?: boolean;
    /** Opens the doubtful matches, offered once songs have been imported. */
    onreview?: () => void;
    /** Status and actions on one line, as the Library's service header. */
    compact?: boolean;
  }

  let { spotify, showMatching = true, onreview, compact = false }: Props = $props();

  const status = $derived(spotify.status);
  const matching = $derived(spotify.matching);
  /** A first sign-in, with nothing of an earlier one left to go on with. */
  const fresh = $derived(
    (status?.state === 'idle' || status?.state === 'done') && !status.signInKept,
  );
  let asking = $state(false);

  const extra = $derived<MenuItem[]>([
    ...(onreview && (status?.imported ?? 0) > 0
      ? [{ label: 'Review doubtful matches', Icon: ListChecksIcon, onselect: onreview }]
      : []),
    ...(status?.signInKept
      ? [{ label: 'Forget Spotify sign-in', Icon: SignOutIcon, onselect: () => void spotify.cancel() }]
      : []),
  ]);

  /** What the button that goes on says, if there is one in this state. */
  const START = {
    idle: 'Import from Spotify',
    done: 'Import from Spotify',
    paused: 'Resume import',
    stopped: 'Try again',
    expired: 'Log in again',
    importing: null,
    coolingDown: null,
  } as const;

  /** Starts an import, after the notice a first sign-in gets. */
  function startImport() {
    if (fresh) asking = true;
    else void spotify.start();
  }
</script>

{#if spotify.error}
  <p class="account-note mt-6" role="alert">
    The Spotify import is not available. Details: {spotify.error}
  </p>
{/if}

{#if status}
  {@const start = START[status.state]}
  <div class={compact ? 'service-bar' : ''}>
  <div class={compact ? 'service-status' : 'mt-6'} role="status">
    {#if status.state === 'importing' && status.update}
      <p>{updateStep(status)}</p>
    {:else if status.state === 'importing'}
      <p>
        {#if status.playlists}
          Importing playlists: {formatNumber(status.playlists.done)} of
          {formatNumber(status.playlists.total)}
        {:else if status.total === null}
          Importing your liked songs…
        {:else if status.read >= status.total}
          Reading your playlists…
        {:else}
          Importing: {formatNumber(status.read)} of {formatNumber(status.total)} songs
        {/if}
      </p>
    {:else if status.state === 'coolingDown'}
      <p>
        Spotify asked Lumen to slow down. The {status.update ? 'update' : 'import'} goes on after
        {formatClock(status.untilMs)}.
      </p>
    {:else if status.state === 'paused'}
      <p>
        The {status.update ? 'update' : 'import'} is paused because Spotify did not answer as it
        should.
      </p>
    {:else if status.state === 'stopped'}
      <p>The {status.update ? 'update' : 'import'} stopped: {status.message}.</p>
    {:else if status.state === 'expired'}
      <!-- Before an update has queued its playlists, Update is what logs in. -->
      <p>
        Your Spotify sign-in expired.
        {status.updatable ? 'Update again to log in.' : 'Log in again to go on.'}
      </p>
    {:else if status.state === 'done'}
      <p>{status.update ? 'Update finished' : 'Import finished'}</p>
    {/if}
  </div>

  <div class={compact ? 'service-actions' : 'mt-3 flex flex-wrap items-center gap-2'}>
    {#if status.updatable}
      <UpdateActions onupdate={() => void spotify.update()} onimport={startImport} {extra} />
    {:else if start}
      <button
        type="button"
        class="chip"
        onclick={(event) => {
          if (fresh) releasePointerFocus(event);
          startImport();
        }}
      >
        {start}
      </button>
    {/if}
    <!-- With a kept sign-in no import is left to cancel: the menu forgets it. -->
    {#if !status.signInKept && status.state !== 'idle' && status.state !== 'done'}
      <button type="button" class="chip" onclick={() => void spotify.cancel()}>
        Cancel {status.update ? 'update' : 'import'}
      </button>
    {/if}
    {#if !status.updatable && extra.length > 0}
      <UpdateActions {extra} />
    {/if}
  </div>
  </div>

  {#if showMatching && matching && matching.total > 0}
    <div class="mt-6" role="status">
      <p>{formatNumber(matching.matched)} of {formatNumber(matching.total)} matched</p>
      {#if matching.state === 'matching'}
        <p class="matching-live"><span class="matching-dot" aria-hidden="true"></span>Matching in background...</p>
      {:else if matching.state === 'done'}
        <p>
          Matching complete{matching.matched < matching.total
            ? ` - ${formatNumber(matching.total - matching.matched)} unmatched`
            : ''}
        </p>
      {:else if matching.state === 'coolingDown'}
        <p>Matching goes on after {formatClock(matching.untilMs)}.</p>
      {:else if matching.state === 'waiting'}
        <p>Matching waits: {matching.message}.</p>
      {/if}
    </div>
    {#if matching.state === 'waiting'}
      <button type="button" class="chip mt-3" onclick={() => void spotify.resumeMatching()}>
        Resume matching
      </button>
    {/if}
  {/if}
{/if}

{#if asking && fresh}
  <ConnectNoticeDialog
    service="spotify-import"
    onconfirm={() => {
      asking = false;
      void spotify.start();
    }}
    oncancel={() => (asking = false)}
  />
{/if}
