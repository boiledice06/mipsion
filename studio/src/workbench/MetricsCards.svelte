<script lang="ts">
  let { values, summary = false }: { values?: readonly string[]; summary?: boolean } = $props();
  const labels = ['Cycles', 'Retired', 'CPI', 'IPC', 'Cache hit rate'];
</script>
{#if values}<span class="fixture-caption">DESIGN FIXTURE · Illustrative metrics</span>{/if}
<div class="metric-cards" class:metric-summary={summary}>
  {#each (summary ? [2, 1, 3] : [0, 1, 2, 3, 4]) as index}
    <div class="metric-card">
      <span>{labels[index]}</span>
      <strong class="technical">{values?.[index] ?? '—'}</strong>
    </div>
  {/each}
</div>
{#if !values}<span class="caption">Execution statistics unavailable</span>{/if}
