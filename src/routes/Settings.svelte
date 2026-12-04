<script lang="ts">
  const sections = [
    { id: 'settings-accounts', title: 'Accounts' },
    { id: 'settings-playback', title: 'Playback' },
    { id: 'settings-about', title: 'About' },
  ];
</script>

<div class="page">
  <h1 class="page-title">Settings</h1>

  {#each sections as { id, title } (id)}
    <section class="mt-9" aria-labelledby={id}>
      <h2 {id} class="shelf-title mb-2">{title}</h2>
    </section>
  {/each}
</div>
