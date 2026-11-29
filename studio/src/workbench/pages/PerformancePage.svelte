<script lang="ts">
  import Panel from '../../design/components/Panel.svelte';
  import MetricsCards from '../MetricsCards.svelte';
  let { values }: { values?: readonly string[] } = $props();
  const events = ['Instruction wait', 'Data wait', 'Load-use', 'Forwarded operands'];
</script>
<div class="page-grid performance-page">
  <div class="metric-region panel-cell">
    <Panel title="Performance" description="Execution statistics"><MetricsCards {values} /></Panel>
  </div>
  {#each ['I-Cache', 'D-Cache'] as title}
    <div class="panel-cell">
      <Panel {title} description="Set and way occupancy">
        <div class="cache-rows" aria-label="Cache occupancy unavailable">
          {#each ['Set', 'Way', 'Valid', 'Tag'] as label}
            <div class="cache-row"><span>{label}</span><span class="data-tile">Unavailable</span></div>
          {/each}
        </div>
      </Panel>
    </div>
  {/each}
  <div class="analysis-region panel-cell">
    <Panel title="Stall / Forwarding Analysis" description="Execution events">
      <div class="analysis-rows">{#each events as event}
        <div><span>{event}</span><span class="empty-track"><span>Unavailable</span></span></div>
      {/each}</div>
    </Panel>
  </div>
</div>
