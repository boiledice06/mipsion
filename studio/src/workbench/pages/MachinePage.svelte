<script lang="ts">
  import Panel from '../../design/components/Panel.svelte';
  import SelectionTabs from '../../design/components/SelectionTabs.svelte';
  import EmptyState from '../../design/components/EmptyState.svelte';
  import type { DesignFixture } from '../design-fixture';
  let { fixture, hasProgram = false }: { fixture?: DesignFixture; hasProgram?: boolean } = $props();
  const banks = ['GPR', 'HI/LO', 'CP0', 'CP1'] as const;
  let bank = $state<(typeof banks)[number]>('GPR');
  const registers = ['$zero', '$t0', '$at', '$t1', '$v0', '$t2', '$v1', '$t3', '$a0', '$t4',
    '$a1', '$t5', '$a2', '$t6', '$a3', '$t7'];
</script>
<div class="page-grid machine-page">
  <div class="primary panel-cell">
    <Panel title="Machine State" description="Committed processor state">
      <SelectionTabs label="Register groups" options={banks} value={bank} onselect={(value) => { bank = value; }} />
      {#if fixture && bank === 'GPR'}<p class="fixture-caption">DESIGN FIXTURE · Register values</p>{/if}
      {#if bank === 'GPR'}
        <div class="register-tiles">{#each registers as register, index}
          <div class="data-tile"><strong class="technical">{register}</strong>
            <span class="technical">{fixture?.registers[index] ? '0x' + fixture.registers[index] : '—'}</span>
          </div>
        {/each}</div>
      {/if}
      {#if !fixture || bank !== 'GPR'}<p class="caption">{bank} values unavailable</p>{/if}
    </Panel>
  </div>
  <div class="side panel-cell">
    <Panel title="Memory Hex Viewer" description="Read-only inspection">
      {#if fixture}
        <p class="fixture-caption">DESIGN FIXTURE · Illustrative memory bytes</p>
        <div class="table-scroll"><table class="memory-table technical">
          <thead><tr><th>Address</th>{#each Array(16) as _, i}<th>{i.toString(16).padStart(2, '0').toUpperCase()}</th>{/each}</tr></thead>
          <tbody>{#each fixture.memory as line, index}
            <tr><th>0x004000{(index * 16).toString(16).padStart(2, '0')}</th>
              {#each line.split(' ') as byte}<td>{byte}</td>{/each}
            </tr>
          {/each}</tbody>
        </table></div>
      {:else}
        <div class="empty-timeline well">
          <div class="timeline-rulers"><span>Address</span><span>Bytes</span></div>
          <EmptyState title="Memory contents unavailable" detail={hasProgram ? 'Memory view unavailable' : 'No program loaded'} />
        </div>
      {/if}
    </Panel>
  </div>
  <div class="bottom panel-cell">
    <Panel title="Address &amp; Change Inspector" description="Selected register or address">
      <EmptyState title="No selection" />
    </Panel>
  </div>
</div>
