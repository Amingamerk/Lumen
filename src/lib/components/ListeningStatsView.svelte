<!--
  Cross-service listening statistics view rendered inside Library's Stats tab.
  Pure SQLite aggregation via Rust; lightweight HTML/CSS bars with zero charting
  dependencies.
-->
<script lang="ts">
  import ChartBarIcon from 'phosphor-svelte/lib/ChartBarIcon';
  import EyeSlashIcon from 'phosphor-svelte/lib/EyeSlashIcon';
  import { untrack } from 'svelte';
  import { describeError } from '../errors';
  import { releasePointerFocus } from '../focus';
  import { countLabel, formatNumber, formatTotalDuration } from '../format';
  import type { ListeningStats, StatsRange } from '../ipc';
  import { SOURCE_NAMES } from '../sources';
  import type { LibraryStore } from '../stores/library.svelte';
  import CoverArt from './CoverArt.svelte';
  import EmptyState from './EmptyState.svelte';
  import Chip from './ui/Chip.svelte';

  interface Props {
    library: LibraryStore;
    onartist: (name: string) => void;
  }

  let { library, onartist }: Props = $props();

  const RANGES: { value: StatsRange; label: string }[] = [
    { value: 'week', label: 'Past 7 days' },
    { value: 'month', label: 'Past 30 days' },
    { value: 'all', label: 'All time' },
  ];

  let range = $state<StatsRange>('week');
  let stats = $state.raw<ListeningStats | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let requestSeq = 0;

  async function load(nextRange: StatsRange) {
    const seq = ++requestSeq;
    loading = stats === null;
    error = null;
    try {
      const result = await library.listeningStats(nextRange);
      if (seq !== requestSeq) return;
      stats = result;
    } catch (err) {
      if (seq !== requestSeq) return;
      error = describeError(err);
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  $effect(() => {
    const currentRange = range;
    void library.revision;
    untrack(() => void load(currentRange));
  });

  function formatListeningTime(ms: number): string {
    if (ms <= 0) return '0 min';
    if (ms < 60_000) return '< 1 min';
    return formatTotalDuration(ms);
  }

  const serviceTotalPlays = $derived(
    stats?.services.reduce((sum, service) => sum + service.plays, 0) ?? 0,
  );
  const topTrackMax = $derived(stats?.topTracks[0]?.plays ?? 1);
  const topArtistMax = $derived(stats?.topArtists[0]?.plays ?? 1);
</script>

<div class="stats-view">
  <div class="stats-header">
    <fieldset class="library-chips">
      <legend class="sr-only">Time range</legend>
      {#each RANGES as { value, label } (value)}
        <Chip
          name="stats-range"
          {value}
          selected={range === value}
          onselect={() => (range = value)}
        >
          {label}
        </Chip>
      {/each}
    </fieldset>

    {#if library.privateSession}
      <p class="stats-private-note" role="status">
        <EyeSlashIcon size={15} aria-hidden="true" />
        <span>Private session is on - new plays are not recorded</span>
      </p>
    {/if}
  </div>

  {#if error}
    <div class="stats-status">
      <p class="text-ink-soft" role="alert">{error}</p>
      <button
        type="button"
        class="btn btn-secondary btn-md mt-3"
        onclick={(event) => {
          releasePointerFocus(event);
          void load(range);
        }}
      >
        Try again
      </button>
    </div>
  {:else if loading && !stats}
    <div class="stats-loading" role="status" aria-label="Loading listening stats…">
      <span class="track-blank"></span>
      <span class="track-blank"></span>
      <span class="track-blank"></span>
    </div>
  {:else if stats && stats.totalPlays === 0}
    <EmptyState Icon={ChartBarIcon} title="No listening stats yet">
      Play music from YouTube Music, SoundCloud, or Spotify to see your breakdown here.
    </EmptyState>
  {:else if stats}
    <section class="stats-ledger" aria-label="Listening summary">
      <div class="stats-metric">
        <span class="stats-metric-label">Listening time</span>
        <strong class="stats-metric-value">{formatListeningTime(stats.totalListenedMs)}</strong>
      </div>
      <div class="stats-metric">
        <span class="stats-metric-label">Total plays</span>
        <strong class="stats-metric-value">{formatNumber(stats.totalPlays)}</strong>
      </div>
      <div class="stats-metric">
        <span class="stats-metric-label">Unique songs</span>
        <strong class="stats-metric-value">{formatNumber(stats.uniqueTracks)}</strong>
      </div>
    </section>

    <section class="stats-section" aria-labelledby="stats-services-title">
      <h2 id="stats-services-title" class="stats-heading">Across services</h2>
      {#if serviceTotalPlays > 0}
        <div
          class="stats-service-bar"
          role="img"
          aria-label={stats.services
            .filter((s) => s.plays > 0)
            .map((s) => `${SOURCE_NAMES[s.source]}: ${Math.round((s.plays / serviceTotalPlays) * 100)}%`)
            .join(', ')}
        >
          {#each stats.services as service (service.source)}
            {#if service.plays > 0}
              <span
                class="service-segment"
                data-source={service.source}
                style:width="{(service.plays / serviceTotalPlays) * 100}%"
              ></span>
            {/if}
          {/each}
        </div>
      {/if}
      <ul class="service-list">
        {#each stats.services as service (service.source)}
          {@const share =
            serviceTotalPlays > 0 ? Math.round((service.plays / serviceTotalPlays) * 100) : 0}
          <li class="service-row">
            <span class="service-name">
              <span class="service-dot" data-source={service.source} aria-hidden="true"></span>
              <span>{SOURCE_NAMES[service.source]}</span>
            </span>
            <span class="service-meta">
              <span>{countLabel(service.plays, 'play', 'plays')}</span>
              <span class="text-ink-faint">{formatListeningTime(service.listenedMs)}</span>
              <span class="service-share">{share}%</span>
            </span>
          </li>
        {/each}
      </ul>
    </section>

    <div class="stats-columns">
      <section class="stats-section" aria-labelledby="stats-tracks-title">
        <h2 id="stats-tracks-title" class="stats-heading">Top tracks</h2>
        {#if stats.topTracks.length === 0}
          <p class="text-ink-faint text-sm">No tracks in this range.</p>
        {:else}
          <ol class="stats-rank-list">
            {#each stats.topTracks as item, index (item.track.id)}
              {@const artists = item.track.artists.join(', ')}
              {@const pct = Math.max(4, Math.round((item.plays / topTrackMax) * 100))}
              <li>
                <button
                  type="button"
                  class="stats-row"
                  aria-label="Play {item.track.title}"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    const ids = stats?.topTracks.map((entry) => entry.track.id) ?? [];
                    void library.play({ kind: 'row', ids }, index, item.track.id);
                  }}
                >
                  <span class="stats-rank">{index + 1}</span>
                  <span class="stats-art">
                    <CoverArt
                      title={item.track.title}
                      trackId={item.track.hasArt ? item.track.id : null}
                    />
                  </span>
                  <span class="stats-row-main">
                    <span class="stats-row-top">
                      <span class="truncate font-semibold" title={item.track.title}>
                        {item.track.title}
                      </span>
                      <span class="stats-count">{countLabel(item.plays, 'play', 'plays')}</span>
                    </span>
                    <span class="stats-row-sub">
                      <span class="truncate" title={artists}>{artists}</span>
                      <span class="shrink-0">{formatListeningTime(item.listenedMs)}</span>
                    </span>
                    <span class="stats-meter" aria-hidden="true">
                      <span class="stats-meter-fill stats-meter-track" style:width="{pct}%"></span>
                    </span>
                  </span>
                </button>
              </li>
            {/each}
          </ol>
        {/if}
      </section>

      <section class="stats-section" aria-labelledby="stats-artists-title">
        <h2 id="stats-artists-title" class="stats-heading">Top artists</h2>
        {#if stats.topArtists.length === 0}
          <p class="text-ink-faint text-sm">No artists in this range.</p>
        {:else}
          <ol class="stats-rank-list">
            {#each stats.topArtists as artist, index (artist.name)}
              {@const pct = Math.max(4, Math.round((artist.plays / topArtistMax) * 100))}
              <li>
                <button
                  type="button"
                  class="stats-row"
                  aria-label="Search for {artist.name}"
                  onclick={(event) => {
                    releasePointerFocus(event);
                    onartist(artist.name);
                  }}
                >
                  <span class="stats-rank">{index + 1}</span>
                  <span class="stats-art stats-art-round">
                    <CoverArt title={artist.name} trackId={artist.coverTrack} />
                  </span>
                  <span class="stats-row-main">
                    <span class="stats-row-top">
                      <span class="truncate font-semibold" title={artist.name}>
                        {artist.name}
                      </span>
                      <span class="stats-count">{countLabel(artist.plays, 'play', 'plays')}</span>
                    </span>
                    <span class="stats-row-sub">
                      <span>{formatListeningTime(artist.listenedMs)}</span>
                    </span>
                    <span class="stats-meter" aria-hidden="true">
                      <span class="stats-meter-fill stats-meter-artist" style:width="{pct}%"></span>
                    </span>
                  </span>
                </button>
              </li>
            {/each}
          </ol>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .stats-view {
    display: flex;
    flex-direction: column;
    gap: 24px;
    max-width: 68rem;
  }

  .stats-header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px 16px;
  }

  .stats-private-note {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border: 1px solid var(--color-edge);
    border-radius: var(--radius-chip);
    background: var(--color-raise);
    color: var(--color-lume-hi);
    font-size: var(--text-meta);
  }

  .stats-loading {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 24px 0;
  }

  .stats-loading .track-blank:nth-child(2) {
    width: 62%;
  }

  .stats-loading .track-blank:nth-child(3) {
    width: 50%;
  }

  .stats-status {
    padding: 24px 0;
  }

  .stats-ledger {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
    border-top: 1px solid var(--color-edge);
  }

  .stats-metric {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 18px 20px;
  }

  .stats-metric + .stats-metric {
    border-left: 1px solid var(--color-edge);
  }

  @media (max-width: 560px) {
    .stats-metric + .stats-metric {
      border-left: 0;
      border-top: 1px solid var(--color-edge);
    }
  }

  .stats-metric-label {
    color: var(--color-ink-faint);
    font-size: var(--text-meta);
  }

  .stats-metric-value {
    color: var(--color-ink);
    font-family: var(--font-display);
    font-size: 1.75rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    line-height: 1.15;
  }

  .stats-section {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 0 0;
    border-top: 1px solid var(--color-edge);
  }

  .stats-heading {
    color: var(--color-ink);
    font-family: var(--font-display);
    font-size: 1.2rem;
    font-weight: 700;
  }

  .stats-service-bar {
    display: flex;
    height: 10px;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-chip);
    background: var(--color-raise);
  }

  .service-segment {
    height: 100%;
  }

  .service-segment[data-source='youtube'],
  .service-dot[data-source='youtube'] {
    background: var(--color-youtube);
  }

  .service-segment[data-source='soundcloud'],
  .service-dot[data-source='soundcloud'] {
    background: var(--color-soundcloud);
  }

  .service-segment[data-source='spotify'],
  .service-dot[data-source='spotify'] {
    background: var(--color-spotify);
  }

  .service-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .service-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: var(--text-body);
  }

  .service-name {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    font-weight: 600;
  }

  .service-dot {
    width: 10px;
    height: 10px;
    border-radius: 999px;
    flex: none;
  }

  .service-meta {
    display: inline-flex;
    align-items: center;
    gap: 14px;
    font-variant-numeric: tabular-nums;
  }

  .service-share {
    min-width: 3ch;
    text-align: right;
    color: var(--color-ink-soft);
    font-weight: 600;
  }

  .stats-columns {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 20px;
    align-items: start;
  }

  .stats-rank-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .stats-row {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 8px;
    border-radius: var(--radius-row);
    text-align: left;
    cursor: pointer;
  }

  .stats-row:hover {
    background: var(--color-raise);
  }

  .stats-rank {
    width: 22px;
    flex: none;
    color: var(--color-ink-faint);
    font-size: var(--text-meta);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  .stats-art {
    width: 40px;
    height: 40px;
    flex: none;
    overflow: hidden;
    border-radius: var(--radius-row);
  }

  .stats-art-round {
    border-radius: 999px;
  }

  .stats-row-main {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .stats-row-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .stats-row-sub {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    color: var(--color-ink-faint);
    font-size: var(--text-table);
    font-variant-numeric: tabular-nums;
  }

  .stats-count {
    flex: none;
    color: var(--color-ink-soft);
    font-size: var(--text-meta);
    font-variant-numeric: tabular-nums;
  }

  .stats-meter {
    display: block;
    height: 3px;
    width: 100%;
    margin-top: 3px;
    border-radius: 999px;
    background: var(--color-raise);
    overflow: hidden;
  }

  .stats-meter-fill {
    display: block;
    height: 100%;
    border-radius: 999px;
  }

  .stats-meter-track {
    background: var(--color-lume);
  }

  .stats-meter-artist {
    background: var(--color-ink-soft);
  }

  @media (prefers-reduced-motion: no-preference) {
    .stats-row {
      transition: background-color var(--duration-hover) var(--ease-glide);
    }
  }
</style>
