<script lang="ts">
  import { onMount } from 'svelte';
  import { AssemblyDocument } from '../editor/document';
  const assemblyDocument = new AssemblyDocument(studio);
  import ActivityBar from './ActivityBar.svelte';
  import ExecutionToolbar from './ExecutionToolbar.svelte';
  import StatusBar from './StatusBar.svelte';
  import TitleBar from './TitleBar.svelte';
  import WorkspacePage from './pages/WorkspacePage.svelte';
  import CircuitPage from './pages/CircuitPage.svelte';
  import PipelinePage from './pages/PipelinePage.svelte';
  import MachinePage from './pages/MachinePage.svelte';
  import PerformancePage from './pages/PerformancePage.svelte';
  import SettingsPage from './pages/SettingsPage.svelte';
  import { designTokens as t } from '../design/generated/tokens';
  import type { DesignFixture } from './design-fixture';
  import type { Page } from './navigation';
  import { readPreferences, savePreferences, type Preferences } from './preferences';
  import { studio } from '../ipc/client';
  let session = $state(studio.store.snapshot);

  let page = $state<Page>('workspace');
  let preferences = $state(readPreferences());
  let layout = $state<'wide' | 'standard' | 'compact'>('wide');
  let workspaceWidths = $state<{ source?: number; standardSource?: number; inspector?: number }>({});
  let inspectorOpen = $state(false);
  let fixture = $state<DesignFixture>();
  let content: HTMLElement;

  onMount(() => {
    const unsubscribe = studio.store.subscribe(value => { session = value; });
    void studio.start().catch(() => {});
    const wide = matchMedia('(min-width: ' + t['layout.wide'] + 'px)');
    const standard = matchMedia('(min-width: ' + t['layout.standard'] + 'px)');
    const update = () => { layout = wide.matches ? 'wide' : standard.matches ? 'standard' : 'compact'; };
    update();
    wide.addEventListener('change', update);
    standard.addEventListener('change', update);
    if (import.meta.env.MODE === 'design-fixture') {
      void import('./design-fixture').then((module) => { fixture = module.fixture; });
    }
    return () => {
      unsubscribe();
      assemblyDocument.dispose();
      wide.removeEventListener('change', update);
      standard.removeEventListener('change', update);
    };
  });

  function select(next: Page) {
    if (page === next) return;
    page = next;
    content.scrollTop = 0;
  }

  function change(next: Preferences) {
    preferences = next;
    savePreferences(next);
  }
</script>

<div class="workbench" data-theme={preferences.theme} data-layout={layout}
  data-reduced-motion={preferences.reducedMotion} data-page={page}>
  <div class="ambient" aria-hidden="true">
    <div class="ambient-indigo"></div><div class="ambient-teal"></div><div class="ambient-ribbons"></div>
  </div>
  <a class="skip-link" href="#workbench-main">Skip to Workbench</a>
  <TitleBar />
  <ExecutionToolbar {session} document={assemblyDocument} />
  <div class="workbench-body">
    <ActivityBar active={page} onselect={select} />
    <main class="workbench-main" id="workbench-main" tabindex="-1" bind:this={content}>
      <div hidden={page !== 'workspace'} style:display={page === 'workspace' ? 'contents' : 'none'}>
        <WorkspacePage document={assemblyDocument} theme={preferences.theme} visible={page === 'workspace'} {layout} {fixture} hasProgram={Boolean(session.status?.engine)} widths={workspaceWidths} {inspectorOpen}
          setWidth={(key, value) => { workspaceWidths[key] = value; }}
          toggleInspector={() => { inspectorOpen = !inspectorOpen; }} />
      </div>
      {#if page === 'circuit'}
        <CircuitPage fixture={Boolean(fixture)} />
      {:else if page === 'pipeline'}
        <PipelinePage sample={fixture?.source} />
      {:else if page === 'machine'}
        <MachinePage {fixture} hasProgram={Boolean(session.status?.engine)} />
      {:else if page === 'performance'}
        <PerformancePage values={fixture?.metrics} />
      {:else if page === 'settings'}
        <SettingsPage {preferences} {change} />
      {/if}
    </main>
  </div>
  <StatusBar {session} />
</div>
