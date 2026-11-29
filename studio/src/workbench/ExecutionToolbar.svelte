<script lang="ts">
  import StatusIndicator from '../design/components/StatusIndicator.svelte';
  const commands = ['Open', 'Assemble', 'Load', 'Run', 'Pause', 'Cycle Step', 'Instruction Step', 'Reset'];
</script>

<section class="execution-toolbar glass" aria-label="Execution">
  <div class="execution-program"><strong>No program loaded</strong><span class="chip">Engine unavailable</span></div>
  <div class="execution-commands" aria-label="Unavailable execution commands">
    {#each commands as command (command)}
      <button type="button" disabled>{command}</button>
    {/each}
  </div>
  <div class="execution-status"><StatusIndicator label="EMPTY" /><span class="technical">Cycle —</span></div>
</section>
