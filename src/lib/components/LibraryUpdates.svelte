<!--
  "Update all" for every service that has been imported, and where each update
  stands while the page shows no one service.
-->
<script lang="ts">
  import { isUpdating, updateStep, type AnyImport } from '../libraryUpdate';
  import type { SourceKind } from '../ipc';
  import { SOURCE_NAMES } from '../sources';

  interface Props {
    services: {
      source: SourceKind;
      status: AnyImport | null;
      /** An update can be asked for now. */
      ready: boolean;
      update: () => void;
      cancel: () => void;
    }[];
    /** Whether to show each update's progress here. */
    progress: boolean;
  }

  let { services, progress }: Props = $props();

  const ready = $derived(services.filter((service) => service.ready && service.status?.updatable));

  const time = (ms: number) =>
    new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

  /** What to say of an update under way or one that did not get through. */
  function line(source: SourceKind, status: AnyImport): string | null {
    if (!status.update) return null;
    switch (status.state) {
      case 'importing':
        return updateStep(status);
      case 'coolingDown':
        return `Asked to slow down, goes on after ${time(status.untilMs)}`;
      case 'stopped':
        return `The update stopped: ${status.message}.`;
      case 'paused':
        return 'The update is paused.';
      case 'expired':
        // In the playlists there is no Update to press: the section logs in.
        return status.updatable
          ? 'The sign-in expired. Update again to log in.'
          : `The sign-in expired. Log in again under ${SOURCE_NAMES[source]} to go on.`;
      default:
        return null;
    }
  }

  const shown = $derived(
    progress
      ? services.flatMap((service) => {
          const { status } = service;
          const text = status && line(service.source, status);
          return status && text ? [{ ...service, text, running: isUpdating(status) }] : [];
        })
      : [],
  );
</script>

{#if ready.length > 0}
  <div class="mt-4">
    <button type="button" class="chip" onclick={() => ready.forEach((service) => service.update())}>
      Update all
    </button>
  </div>
{/if}

{#if shown.length > 0}
  <ul class="mt-3 flex flex-col gap-2">
    {#each shown as service (service.source)}
      <li class="flex flex-wrap items-center gap-2">
        <span role="status">{SOURCE_NAMES[service.source]}: {service.text}</span>
        {#if service.running}
          <button type="button" class="chip" onclick={service.cancel}>
            Cancel {SOURCE_NAMES[service.source]} update
          </button>
        {/if}
      </li>
    {/each}
  </ul>
{/if}
