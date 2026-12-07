<!-- Says what connecting a service means, before its login window opens. -->
<script lang="ts">
  import XIcon from 'phosphor-svelte/lib/XIcon';
  import { dialogFocus, releasePointerFocus } from '../focus';

  interface Props {
    service: 'youtube' | 'soundcloud' | 'spotify-import' | 'spotify-playback';
    onconfirm: () => void;
    oncancel: () => void;
  }

  let { service, onconfirm, oncancel }: Props = $props();

  const NAMES: Record<Props['service'], { title: string; site: string }> = {
    youtube: { title: 'YouTube Music', site: 'YouTube Music' },
    soundcloud: { title: 'SoundCloud', site: 'SoundCloud' },
    'spotify-import': { title: 'Spotify import', site: 'Spotify' },
    'spotify-playback': { title: 'Spotify playback', site: 'Spotify' },
  };

  const names = $derived(NAMES[service]);
  const playback = $derived(service === 'spotify-playback');
  // Starts unchecked every time: the dialog is removed when it closes.
  let separate = $state(false);
  const uid = $props.id();
</script>

<div class="picker-backdrop" role="presentation" onclick={oncancel}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    use:dialogFocus={{ onclose: oncancel, initial: '[data-safe-action]' }}
    class="picker overflow-y-auto"
    role="dialog"
    aria-modal="true"
    aria-labelledby="{uid}-title"
    aria-describedby="{uid}-detail"
    tabindex="-1"
    onclick={(event) => event.stopPropagation()}
  >
    <div class="flex items-start justify-between gap-4">
      <h2 id="{uid}-title" class="font-display text-ink min-w-0 text-lg font-semibold break-words">
        Before you connect {names.title}
      </h2>
      <button
        type="button"
        class="step flex-none"
        aria-label="Close"
        onclick={(event) => {
          releasePointerFocus(event);
          oncancel();
        }}
      >
        <XIcon size={16} aria-hidden="true" />
      </button>
    </div>

    <div id="{uid}-detail" class="text-ink-soft flex flex-col gap-3 text-[15px]">
      {#if playback}
        <p>
          Lumen plays Spotify songs in Spotify's own web player, hidden inside Lumen, and mutes and
          skips its ads. That is against Spotify's terms, and the account may get banned.
        </p>
        <p><strong>Use a separate free Spotify account, never your main one.</strong></p>
        <p>It is only needed for songs without a YouTube Music or SoundCloud match.</p>
      {:else}
        <p>
          You sign in on the {names.site} website in a Lumen window. This is not an official API, so
          {names.site} has not approved Lumen.
        </p>
        <p>Lumen paces its requests and backs off when {names.site} asks it to slow down.</p>
        <p>Your sign-in is kept in Windows Credential Manager on this PC.</p>
        {#if service === 'spotify-import'}
          <p>
            Lumen reads your library once and forgets the sign-in after the import and matching are
            done. The songs play from YouTube Music or SoundCloud.
          </p>
        {/if}
      {/if}
    </div>

    {#if playback}
      <label class="text-ink flex items-start gap-2 text-[15px]">
        <input type="checkbox" class="mt-1 flex-none" bind:checked={separate} />
        I am using a separate free Spotify account, not my main one
      </label>
    {/if}

    <div class="flex flex-wrap justify-end gap-2">
      <button
        type="button"
        class="chip"
        data-safe-action
        onclick={(event) => {
          releasePointerFocus(event);
          oncancel();
        }}
      >
        Cancel
      </button>
      <button
        type="button"
        class="chip"
        disabled={playback && !separate}
        onclick={(event) => {
          releasePointerFocus(event);
          onconfirm();
        }}
      >
        Continue to {names.site}
      </button>
    </div>
  </div>
</div>
