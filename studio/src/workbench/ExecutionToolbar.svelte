<script lang="ts">
  import StatusIndicator from '../design/components/StatusIndicator.svelte';
  import { studio } from '../ipc/client';
  import type { StoreState } from '../ipc/store';
  let { session }: { session: StoreState } = $props();
  const commands = ['Open', 'Assemble', 'Load', 'Run', 'Pause', 'Cycle Step', 'Instruction Step', 'Reset'];
  const connected = $derived(session.connection === 'connected');
  const loaded = $derived(Boolean(session.status?.engine));
  const running = $derived(session.status?.state.kind === 'running');
  const label = $derived(session.status?.state.kind.toUpperCase() ?? 'EMPTY');
  function enabled(command: string) {
    if (!connected || !loaded || session.status?.state.kind === 'closed') return false;
    if (command === 'Pause') return running && !session.pending.includes('pause');
    if (running || session.pending.length) return false;
    return command === 'Run' || command === 'Reset' ||
      (command === 'Instruction Step' && session.capabilities?.instructionStep) ||
      (command === 'Cycle Step' && session.capabilities?.cycleStep);
  }
  async function execute(command: string) {
    try {
      if (command === 'Pause') await studio.priority({ kind: 'pause' });
      else if (command === 'Run') await studio.call({ kind: 'run', value: { boundaries: '100000' } });
      else if (command === 'Cycle Step') await studio.call({ kind: 'cycleStep' });
      else if (command === 'Instruction Step') await studio.call({ kind: 'instructionStep', value: { budget: '1000000' } });
      else if (command === 'Reset') await studio.call({ kind: 'reset' });
    } catch (error) { studio.store.error(error); }
  }
</script>

<section class="execution-toolbar glass" aria-label="Execution">
  <div class="execution-program"><strong>{loaded ? 'Program loaded' : 'No program loaded'}</strong><span class="chip">{session.status?.engine?.kind ?? 'Engine unavailable'}</span></div>
  <div class="execution-commands" aria-label="Execution commands">
    {#each commands as command (command)}
      <button type="button" disabled={!enabled(command)} onclick={() => { void execute(command); }}>{command}</button>
    {/each}
  </div>
  <div class="execution-status" title={session.errors.at(-1) ?? session.connection}><StatusIndicator {label} /><span class="technical">Cycle {session.status?.cycles ?? '—'}{session.pending.length ? ' · Pending' : ''}</span></div>
</section>
