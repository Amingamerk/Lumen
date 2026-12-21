<script lang="ts">
  import { releasePointerFocus } from '../../focus';
  import type { AboutStore } from '../../stores/about.svelte';
  import type { LogsStore } from '../../stores/logs.svelte';

  interface Props {
    about: AboutStore;
    logs: LogsStore;
  }

  let { about, logs }: Props = $props();

  const uid = $props.id();
  const logsId = `${uid}-logs`;
  const diagnosticsId = `${uid}-diagnostics`;
</script>

<section class="mt-9" aria-labelledby="settings-about">
  <h2 id="settings-about" class="shelf-title mb-2">About</h2>
  <div class="settings-card">
  {#if about.info}
    <div class="settings-about text-ink-faint text-sm" aria-label="Versions">
      <p>Lumen {about.info.lumenVersion}</p>
      <p>yt-dlp {about.info.ytdlpVersion} ({about.info.ytdlpSource})</p>
      {#if about.info.denoVersion}<p>Deno {about.info.denoVersion}</p>{/if}
    </div>
    {#if about.info.ytdlpUpdateRejected}
      <p class="mt-2 text-ink-faint text-sm" role="status">
        An updated yt-dlp was rejected after repeated playback failures; the bundled version is in use.
      </p>
    {/if}
    {#if about.info.licensesAvailable}
      <div class="setting mt-4">
        <div>
          <p class="font-semibold">Third-party licences</p>
          <p class="text-ink-faint mt-1 text-sm">Notices for bundled third-party software.</p>
        </div>
        <button
          type="button"
          class="btn btn-secondary btn-md flex-none"
          onclick={(event) => {
            releasePointerFocus(event);
            void about.openLicensesFolder();
          }}
        >
          Open licences folder
        </button>
      </div>
    {/if}
  {/if}
  {#if about.error}<p class="mt-2 text-sm" role="alert">{about.error}</p>{/if}
  <div class="setting mt-4">
    <div>
      <p class="font-semibold">Diagnostics</p>
      <p id="{diagnosticsId}-detail" class="text-ink-faint mt-1 text-sm">
        Versions, service states and the end of the log, to paste into a bug report.
      </p>
      <p class="mt-1 text-sm" role="status">{about.copied ? 'Copied' : ''}</p>
    </div>
    <button
      type="button"
      class="btn btn-secondary btn-md flex-none"
      aria-describedby="{diagnosticsId}-detail"
      onclick={(event) => {
        releasePointerFocus(event);
        void about.copyDiagnostics();
      }}
    >
      Copy diagnostics
    </button>
  </div>
  <div class="setting mt-4">
    <div>
      <p id="{logsId}-title" class="font-semibold">Logs</p>
      <p id="{logsId}-detail" class="text-ink-faint mt-1 text-sm">
        Local error logs. Contains no passwords or cookies.
      </p>
    </div>
    <button
      type="button"
      class="btn btn-secondary btn-md flex-none"
      aria-describedby="{logsId}-detail"
      onclick={(event) => {
        releasePointerFocus(event);
        void logs.openFolder();
      }}
    >
      Open logs folder
    </button>
  </div>
  </div>
</section>

<style>
  .settings-about {
    display: grid;
    gap: 0.25rem;
    max-width: 40rem;
  }

  .setting {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
    padding-block: 0.75rem;
  }

  .setting + .setting {
    border-top: 1px solid var(--color-edge);
  }
</style>
