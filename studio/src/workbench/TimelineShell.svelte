<script lang="ts">
  import EmptyState from '../design/components/EmptyState.svelte';
  let { sample, wide = false, hasProgram = false }: { sample?: readonly string[]; wide?: boolean; hasProgram?: boolean } = $props();
  const stages = ['IF', 'ID', 'EX', 'MEM', 'WB'];
</script>
{#if sample}
  <div class="fixture-caption">DESIGN FIXTURE · Illustrative timeline</div>
  <div class="table-scroll">
    <table class="timeline-table">
      <thead><tr><th>Instruction</th>{#each Array(wide ? 11 : 8) as _, i}<th>C{i + 1}</th>{/each}</tr></thead>
      <tbody>
        {#each sample.slice(2, 7) as instruction, row}
          <tr>
            <th>{instruction}</th>
            {#each Array(wide ? 11 : 8) as _, col}
              {@const stage = stages[col - row]}
              <td>{#if stage}<span data-stage={stage.toLowerCase()}>{stage}</span>{/if}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else}
  <div class="empty-timeline well">
    <div class="timeline-rulers"><span>Instruction</span><span>Cycles</span></div>
    <EmptyState title="No trace available" detail={hasProgram ? 'Timeline view unavailable' : 'No program loaded'} />
  </div>
{/if}
