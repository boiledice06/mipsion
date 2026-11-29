<script lang="ts">
  import Panel from '../../design/components/Panel.svelte';
  import SettingsRow from '../../design/components/SettingsRow.svelte';
  import CircuitSchematic from '../CircuitSchematic.svelte';
  let { fixture = false }: { fixture?: boolean } = $props();
  const stages = ['IF', 'ID', 'EX', 'MEM', 'WB'] as const;
  const names = { IF: 'Instruction fetch', ID: 'Instruction decode', EX: 'Execute',
    MEM: 'Memory access', WB: 'Writeback' };
  let stage = $state<(typeof stages)[number] | undefined>();
  const signals = ['Dynamic instruction', 'Program counter', 'Operand A', 'Operand B', 'ALU result', 'Forwarding'];
</script>
<div class="page-grid circuit-page">
  <div class="primary panel-cell">
    <Panel title="Circuit Studio" description="Full datapath · Conceptual schematic">
      <CircuitSchematic {fixture} />
      <div class="surface-legend schematic-controls" role="group" aria-label="Datapath presentation">
        <button type="button" aria-pressed={!stage} onclick={() => { stage = undefined; }}>Full datapath</button>
        <button type="button" disabled title="Auto-follow requires execution observations">Auto-follow</button>
        <button type="button" aria-pressed={stage === 'EX'} onclick={() => { stage = 'EX'; }}>EX focus</button>
        <button type="button" disabled title="Camera controls unavailable">Zoom</button>
      </div>
      <div class="surface-legend">
        <span class={fixture ? 'fixture-caption' : 'caption'}>{fixture ? 'DESIGN FIXTURE · Static signal highlights' : 'Conceptual control'}</span>
        <span class="caption">Live signals unavailable</span>
      </div>
    </Panel>
  </div>
  <div class="side panel-cell">
    <Panel title="Signal Inspector" description={stage ? names[stage] + ' · Conceptual' : 'No signal selected'}>
      <div class="settings-stack">
        {#each signals as signal}<SettingsRow title={signal} />{/each}
      </div>
      <p class="caption">Signal values require an execution observation.</p>
    </Panel>
  </div>
  <div class="bottom panel-cell">
    <Panel title="Stage focus">
      <div class="stage-strip" role="group" aria-label="Conceptual stage focus">
        {#each stages as label}
          <button type="button" data-stage={label.toLowerCase()} aria-pressed={stage === label}
            title={names[label]} onclick={() => { stage = stage === label ? undefined : label; }}>{label}</button>
        {/each}
      </div>
    </Panel>
  </div>
</div>
