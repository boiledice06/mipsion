<script lang="ts">
  import StatusIndicator from '../design/components/StatusIndicator.svelte';
  import type { StoreState } from '../ipc/store';
  let { session }: { session: StoreState } = $props();
  const label = $derived(session.status?.state.kind.toUpperCase() ?? 'EMPTY');
</script>
<footer class="status-bar">
  <div title={session.errors.at(-1) ?? session.connection}><StatusIndicator {label} /><span>{session.status?.engine ? 'Generation ' + session.status.generation + ' · ' + session.connection : 'No program loaded'}</span></div>
  <span>MIPS32 Release 2 · Session {session.session ?? '—'}</span>
  <span>Core v0.8.1</span>
</footer>
