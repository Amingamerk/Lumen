<!-- Picks the YouTube Music song that plays an imported one, from a search. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import { describeError } from '../errors';
  import { releasePointerFocus } from '../focus';
  import { formatDuration } from '../format';
  import type { Candidate } from '../ipc';
  import Dialog from './ui/Dialog.svelte';

  interface Props {
    /** The imported song's title. */
    title: string;
    /** What the search box starts with. */
    query: string;
    /** One search in Rust. Sent only when asked for. */
    onsearch: (query: string) => Promise<Candidate[]>;
    onuse: (video: string) => Promise<void>;
    onclose: () => void;
  }

  let { title, query, onsearch, onuse, onclose }: Props = $props();

  let text = $state(untrack(() => query));
  let found = $state.raw<Candidate[] | null>(null);
  let problem = $state.raw<string | null>(null);
  let busy = $state(false);

  /** One request at a time, with what went wrong shown here. */
  async function ask(request: () => Promise<void>) {
    if (busy) return;
    busy = true;
    problem = null;
    try {
      await request();
    } catch (error) {
      problem = describeError(error);
    } finally {
      busy = false;
    }
  }

  function search(event: SubmitEvent) {
    event.preventDefault();
    if (!text.trim()) return;
    void ask(async () => {
      found = null;
      found = await onsearch(text);
    });
  }

  function use(video: string) {
    void ask(async () => {
      await onuse(video);
      onclose();
    });
  }
</script>

<Dialog title={`Choose a song for “${title}”`} initial="input" {onclose}>
  <form class="flex gap-2" onsubmit={search}>
    <input
      class="picker-name"
      type="search"
      name="replacement"
      aria-label="Search YouTube Music"
      autocomplete="off"
      spellcheck="false"
      bind:value={text}
    />
    <button type="submit" class="chip" disabled={busy || !text.trim()}>Search</button>
  </form>

  {#if problem}
    <p class="text-ink-soft text-[15px]" role="alert">That did not work. Details: {problem}</p>
  {:else if busy}
    <p class="text-ink-soft text-[15px]" role="status">Searching…</p>
  {:else if found?.length === 0}
    <p class="text-ink-soft text-[15px]" role="status">No songs found.</p>
  {/if}

  {#if found?.length}
    <ul class="picker-list scroller">
      {#each found as song (song.video)}
        <li>
          <button
            type="button"
            class="nav-link h-14 w-full justify-between gap-3"
            aria-label="Use {song.title}"
            disabled={busy}
            onclick={(event) => {
              releasePointerFocus(event);
              use(song.video);
            }}
          >
            <span class="min-w-0 text-left">
              <span class="block truncate">{song.title}</span>
              <span class="text-ink-faint block truncate text-[13px]">
                {song.artists.join(', ')}
              </span>
            </span>
            <span class="text-ink-faint flex-none text-[13px] tabular-nums">
              {song.durationMs > 0 ? formatDuration(song.durationMs) : ''}
            </span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</Dialog>
