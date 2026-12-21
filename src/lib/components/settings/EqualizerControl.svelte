<!-- Six-band equalizer: switch, preset list, reset and one vertical slider per band over a live curve. -->
<script lang="ts">
  import {
    CURVE_HEIGHT,
    CURVE_WIDTH,
    EQUALIZER_BANDS,
    EQUALIZER_LIMIT_DB,
    EQUALIZER_PRESETS,
    PRESET_CUSTOM,
    curvePath,
    formatGain,
    bandX,
    reset,
    withBand,
    withPreset,
  } from '../../equalizer';
  import type { Equalizer } from '../../ipc';
  import Button from '../ui/Button.svelte';

  interface Props {
    /** `null` until Rust has answered. */
    equalizer: Equalizer | null;
    /** Called with the whole new equalizer for every change, also while a slider is dragged. */
    onchange: (next: Equalizer) => void;
  }

  let { equalizer, onchange }: Props = $props();

  const uid = $props.id();
  const switchId = `${uid}-eq-switch`;
  const detailId = `${uid}-eq-detail`;
  const presetId = `${uid}-eq-preset`;

  const current = $derived<Equalizer>(
    equalizer ?? { enabled: false, preset: 'Flat', bands: EQUALIZER_BANDS.map(() => 0) },
  );
  const loading = $derived(equalizer === null);
  const path = $derived(curvePath(current.bands));
  const areaPath = $derived(
    path ? `${path} L ${CURVE_WIDTH} ${CURVE_HEIGHT / 2} L 0 ${CURVE_HEIGHT / 2} Z` : '',
  );
</script>

<div class="eq" class:eq-off={!current.enabled}>
  <div class="eq-head">
    <div>
      <label for={switchId} class="setting-label font-semibold">Equalizer</label>
      <p id={detailId} class="text-ink-faint mt-1 text-sm">
        Shape the sound in six bands. Applies to YouTube Music, SoundCloud and matched Spotify
        tracks, not to Spotify's own web player.
      </p>
    </div>
    <input
      id={switchId}
      type="checkbox"
      role="switch"
      class="setting-switch"
      aria-describedby={detailId}
      checked={current.enabled}
      disabled={loading}
      onchange={(event) => onchange({ ...current, enabled: event.currentTarget.checked })}
    />
  </div>

  <div class="eq-tools">
    <label for={presetId} class="text-ink-soft text-sm font-semibold">Preset</label>
    <select
      id={presetId}
      class="setting-select"
      value={current.preset}
      disabled={loading}
      onchange={(event) => onchange(withPreset(current, event.currentTarget.value))}
    >
      {#each EQUALIZER_PRESETS as preset (preset.name)}
        <option value={preset.name}>{preset.name}</option>
      {/each}
      <option value={PRESET_CUSTOM}>{PRESET_CUSTOM}</option>
    </select>
    <Button size="sm" disabled={loading} onclick={() => onchange(reset(current))}>Reset</Button>
  </div>

  <div class="eq-chart">
    <div class="eq-scale" aria-hidden="true">
      <span>+{EQUALIZER_LIMIT_DB} dB</span>
      <span>0 dB</span>
      <span>-{EQUALIZER_LIMIT_DB} dB</span>
    </div>
    <div class="eq-stage">
      <svg
        class="eq-curve"
        viewBox="0 0 {CURVE_WIDTH} {CURVE_HEIGHT}"
        preserveAspectRatio="none"
        aria-hidden="true"
        data-testid="eq-curve"
      >
        <line class="eq-zero" x1="0" x2={CURVE_WIDTH} y1={CURVE_HEIGHT / 2} y2={CURVE_HEIGHT / 2} />
        {#each EQUALIZER_BANDS as label, i (label)}
          <line class="eq-guide" x1={bandX(i)} x2={bandX(i)} y1="0" y2={CURVE_HEIGHT} />
        {/each}
        <path class="eq-area" d={areaPath} />
        <path class="eq-line" d={path} />
      </svg>
      <div class="eq-sliders">
        {#each EQUALIZER_BANDS as label, i (label)}
          <input
            type="range"
            class="eq-slider"
            min={-EQUALIZER_LIMIT_DB}
            max={EQUALIZER_LIMIT_DB}
            step="0.5"
            aria-label={label}
            aria-valuetext={formatGain(current.bands[i])}
            value={current.bands[i]}
            disabled={loading}
            oninput={(event) => onchange(withBand(current, i, event.currentTarget.valueAsNumber))}
          />
        {/each}
      </div>
    </div>
    <div class="eq-labels" aria-hidden="true">
      {#each EQUALIZER_BANDS as label, i (label)}
        <span class="eq-label">
          <span class="eq-freq">{label}</span>
          <span class="eq-gain">{formatGain(current.bands[i])}</span>
        </span>
      {/each}
    </div>
  </div>
</div>

<style>
  .eq {
    --eq-pad: 9px;
    padding-block: 0.75rem;
    border-block: 1px solid var(--color-edge);
  }

  .eq-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1.5rem;
    max-width: 40rem;
  }

  .eq-tools {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin-top: 1rem;
  }

  .eq-chart {
    display: grid;
    grid-template-columns: 3.25rem 1fr;
    column-gap: 0.5rem;
    margin-top: 1rem;
    transition: opacity 0.2s ease;
  }

  .eq-off .eq-chart {
    opacity: 0.45;
  }

  .eq-scale {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding-block: calc(var(--eq-pad) - 0.5em) calc(var(--eq-pad) - 0.5em);
    color: var(--color-ink-faint);
    font-size: 0.6875rem;
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  .eq-stage {
    position: relative;
    height: 11rem;
    border-radius: var(--radius-card);
    background: var(--color-deck);
  }

  .eq-curve {
    position: absolute;
    inset: var(--eq-pad) 0;
    width: 100%;
    height: calc(100% - var(--eq-pad) * 2);
    overflow: visible;
    pointer-events: none;
  }

  .eq-zero,
  .eq-guide {
    stroke: var(--color-edge);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }

  .eq-zero {
    stroke: color-mix(in oklab, var(--color-ink-faint) 45%, transparent);
    stroke-dasharray: 3 4;
  }

  .eq-area {
    fill: color-mix(in oklab, var(--color-lume) 16%, transparent);
  }

  .eq-line {
    fill: none;
    stroke: var(--color-lume);
    stroke-width: 2.5;
    stroke-linecap: round;
    vector-effect: non-scaling-stroke;
  }

  .eq-sliders {
    position: absolute;
    inset: 0;
    display: grid;
    grid-template-columns: repeat(6, 1fr);
  }

  .eq-slider {
    justify-self: center;
    width: 28px;
    height: 100%;
    margin: 0;
    padding: 0;
    appearance: none;
    background: transparent;
    cursor: pointer;
    writing-mode: vertical-lr;
    direction: rtl;
  }

  .eq-slider::-webkit-slider-runnable-track {
    width: 4px;
    border-radius: 2px;
    background: transparent;
  }

  .eq-slider::-webkit-slider-thumb {
    width: calc(var(--eq-pad) * 2);
    height: calc(var(--eq-pad) * 2);
    margin-left: calc(2px - var(--eq-pad));
    border: 2px solid var(--color-lume);
    border-radius: 50%;
    appearance: none;
    background: var(--color-night);
    transition: transform 0.12s ease;
  }

  .eq-slider:hover:not(:disabled)::-webkit-slider-thumb,
  .eq-slider:active:not(:disabled)::-webkit-slider-thumb {
    background: var(--color-lume);
    transform: scale(1.15);
  }

  .eq-slider:focus-visible {
    outline: none;
  }

  .eq-slider:focus-visible::-webkit-slider-thumb {
    outline: 2px solid var(--color-lume-hi);
    outline-offset: 2px;
  }

  .eq-slider:disabled {
    cursor: default;
  }

  .eq-labels {
    grid-column: 2;
    display: grid;
    grid-template-columns: repeat(6, 1fr);
    margin-top: 0.5rem;
    text-align: center;
  }

  .eq-label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 0.75rem;
  }

  .eq-freq {
    color: var(--color-ink-soft);
    font-weight: 600;
  }

  .eq-gain {
    color: var(--color-ink-faint);
    font-variant-numeric: tabular-nums;
  }

  @media (prefers-reduced-motion: reduce) {
    .eq-chart,
    .eq-slider::-webkit-slider-thumb {
      transition: none;
    }
  }
</style>
