<!-- Three bars that move while the song plays and stand still while it is paused. -->
<script lang="ts">
  interface Props {
    paused?: boolean;
  }

  let { paused = false }: Props = $props();
</script>

<span class="bars" data-paused={paused || undefined} role="img" aria-label={paused ? 'Paused' : 'Playing'}>
  <span></span><span></span><span></span>
</span>
