<script lang="ts">
  import AccountControl from '../lib/components/AccountControl.svelte';
  import SoundcloudControl from '../lib/components/SoundcloudControl.svelte';
  import SpotifyImportControl from '../lib/components/SpotifyImportControl.svelte';
  import SpotifyPlaybackControl from '../lib/components/SpotifyPlaybackControl.svelte';
  import type { AccountStore } from '../lib/stores/account.svelte';
  import type { SoundcloudStore } from '../lib/stores/soundcloud.svelte';
  import type { SpotifyStore } from '../lib/stores/spotify.svelte';
  import type { SpotifyPlaybackStore } from '../lib/stores/spotifyPlayback.svelte';
  import type { YoutubeStore } from '../lib/stores/youtube.svelte';

  interface Props {
    account: AccountStore;
    youtube: YoutubeStore;
    soundcloud: SoundcloudStore;
    spotify: SpotifyStore;
    spotifyAccount: SpotifyPlaybackStore;
  }

  let { account, youtube, soundcloud, spotify, spotifyAccount }: Props = $props();

  const spotifyImportId = $props.id();
</script>

<div class="page">
  <h1 class="page-title">Settings</h1>

  <section class="mt-9" aria-labelledby="settings-accounts">
    <h2 id="settings-accounts" class="shelf-title mb-2">Accounts</h2>
    <div class="settings-accounts">
      {#if account.status}
        <AccountControl
          status={account.status}
          youtube={youtube.status}
          onsignin={() => void account.signIn()}
          ondisconnect={() => void account.disconnect()}
          onresume={() => void youtube.resume()}
        />
      {/if}
      {#if soundcloud.status}
        <SoundcloudControl
          status={soundcloud.status}
          onlogin={() => void soundcloud.logIn()}
          ondisconnect={() => void soundcloud.disconnect()}
          oncheck={() => void soundcloud.check()}
          onresume={() => void soundcloud.resume()}
        />
      {/if}
      <section class="account" aria-labelledby={spotifyImportId}>
        <h2 id={spotifyImportId} class="text-ink-soft font-semibold">Spotify import</h2>
        <SpotifyImportControl {spotify} />
      </section>
      {#if spotifyAccount.status}
        <SpotifyPlaybackControl
          status={spotifyAccount.status}
          onconnect={() => void spotifyAccount.logIn()}
          ondisconnect={() => void spotifyAccount.disconnect()}
        />
      {/if}
    </div>
  </section>

  {#each [{ id: 'settings-playback', title: 'Playback' }, { id: 'settings-about', title: 'About' }] as { id, title } (id)}
    <section class="mt-9" aria-labelledby={id}>
      <h2 {id} class="shelf-title mb-2">{title}</h2>
    </section>
  {/each}
</div>

<style>
  .settings-accounts {
    display: grid;
    gap: 0.75rem;
    max-width: 32rem;
  }
</style>
