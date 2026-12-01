<script lang="ts">
  import StatusIndicator from '../design/components/StatusIndicator.svelte';
  import { studio } from '../ipc/client';
  import { onMount } from 'svelte';
  import type { AssemblyDocument } from '../editor/document';
  import type { StoreState } from '../ipc/store';
  let { session, document: doc }: { session: StoreState; document: AssemblyDocument } = $props();
  const initialState=()=>doc.snapshot;
  let source = $state(initialState());
  let fileInput: HTMLInputElement;
  onMount(() => doc.subscribe(s => {source=s;}));
  async function openFile(event: Event) {
    const input=event.currentTarget as HTMLInputElement, file=input.files?.[0];
    try {if(file){if(file.size>256*1024)throw new Error('Source exceeds 256 KiB');const bytes=await file.arrayBuffer();const text=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(bytes);doc.edit(text);}}
    catch(e){studio.store.error(e);}finally{input.value='';}
  }
  const commands = ['Open', 'Assemble', 'Load', 'Run', 'Pause', 'Cycle Step', 'Instruction Step', 'Reset'];
  const connected = $derived(session.connection === 'connected');
  const loaded = $derived(Boolean(session.status?.engine));
  const running = $derived(session.status?.state.kind === 'running');
  const label = $derived(session.status?.state.kind.toUpperCase() ?? 'EMPTY');
  function enabled(command: string) {
    if(command === 'Open')return !source.busy;
    if(command === 'Assemble')return connected && !source.busy && !session.pending.length && session.status?.state.kind !== 'closed';
    if(command === 'Load')return connected && !source.busy && source.assembled===source.revision && doc.canLoad && !running && !session.pending.length;
    if(command === 'Pause')return Boolean(session.session && running && !session.pending.includes('pause'));
    if (!connected || !loaded || session.status?.state.kind === 'closed') return false;
    if (running || session.pending.length) return false;
    return command === 'Run' || command === 'Reset' ||
      (command === 'Instruction Step' && session.capabilities?.instructionStep) ||
      (command === 'Cycle Step' && session.capabilities?.cycleStep);
  }
  async function execute(command: string) {
    try {
      if(command === 'Open')fileInput.click();
      else if(command === 'Assemble')await doc.assemble();
      else if(command === 'Load')await doc.load();
      else if (command === 'Pause') await studio.priority({ kind: 'pause' });
      else if (command === 'Run') await studio.call({ kind: 'run', value: { boundaries: '100000' } });
      else if (command === 'Cycle Step') await studio.call({ kind: 'cycleStep' });
      else if (command === 'Instruction Step') await studio.call({ kind: 'instructionStep', value: { budget: '1000000' } });
      else if (command === 'Reset') await studio.call({ kind: 'reset' });
    } catch (error) { studio.store.error(error); }
  }
</script>

<input type="file" accept=".s,.asm,.txt" aria-label="Open assembly source" hidden bind:this={fileInput} onchange={openFile} />
<section class="execution-toolbar glass" aria-label="Execution">
  <div class="execution-program"><strong>{loaded ? 'Program loaded' : 'No program loaded'}</strong><span class="chip">{session.status?.engine?.kind ?? 'Engine unavailable'}</span></div>
  <div class="execution-commands" aria-label="Execution commands">
    {#each commands as command (command)}
      <button type="button" disabled={!enabled(command)} onclick={() => { void execute(command); }}>{command}</button>
    {/each}
  </div>
  {#if session.connection === 'resyncRequired'}
    <button type="button" onclick={() => {void (studio.metrics.fatal ? studio.recoverView() : studio.priority({kind:'resync',value:{generation:session.status?.generation ?? '0',first:(BigInt(session.status?.observations ?? '0')+1n).toString()}})).catch(e => studio.store.error(e));}}>Recover connection</button>
  {/if}
  <div class="execution-status" title={session.errors.at(-1) ?? session.connection}><StatusIndicator {label} /><span class="technical">Cycle {session.status?.cycles ?? '—'}{session.pending.length ? ' · Pending' : ''}</span></div>
</section>
