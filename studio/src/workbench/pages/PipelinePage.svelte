<script lang="ts">
  import Panel from '../../design/components/Panel.svelte';
  import TimelineShell from '../TimelineShell.svelte';
  let { sample }: { sample?: readonly string[] } = $props();
  const latches = ['IF/ID · fetched word', 'ID/EX · captured operands', 'EX/MEM · pending effect',
    'MEM/WB · pending write', 'WB · retirement outcome'];
  const events = ['Forwarding', 'Stall', 'Retirement'];
</script>
<div class="page-grid pipeline-page">
  <div class="primary panel-cell">
    <Panel title="Pipeline Studio" description="Dynamic instructions × cycles"><TimelineShell {sample} wide /></Panel>
  </div>
  <div class="side panel-cell">
    <Panel title="Latch Inspector" description="Post-cycle snapshot">
      <div class="tile-stack">{#each latches as title}
        <div class="data-tile"><strong>{title}</strong><span>Snapshot unavailable</span></div>
      {/each}</div>
    </Panel>
  </div>
  <div class="bottom panel-cell">
    <Panel title="Cycle events" description="No cycle selected">
      <div class="event-cards">{#each events as event}
        <div class="data-tile"><strong>{event}</strong><span>Unavailable</span></div>
      {/each}</div>
    </Panel>
  </div>
</div>
