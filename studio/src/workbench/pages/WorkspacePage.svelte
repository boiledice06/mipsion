<script lang="ts">
  import AssemblyEditor from '../../editor/AssemblyEditor.svelte';
  import type { AssemblyDocument } from '../../editor/document';
  import type { ThemeName } from '../../design/generated/tokens';
  import EmptyState from '../../design/components/EmptyState.svelte';
  import Panel from '../../design/components/Panel.svelte';
  import ResizeHandle from '../../design/components/ResizeHandle.svelte';
  import SelectionTabs from '../../design/components/SelectionTabs.svelte';
  import { designTokens as t } from '../../design/generated/tokens';
  import CircuitSchematic from '../CircuitSchematic.svelte';
  import TimelineShell from '../TimelineShell.svelte';
  import MetricsCards from '../MetricsCards.svelte';
  import type { DesignFixture } from '../design-fixture';

  let { document, theme, visible, layout, fixture, widths, setWidth, inspectorOpen, toggleInspector, hasProgram = false }: {
    document: AssemblyDocument; theme: ThemeName; visible: boolean;
    layout: 'wide' | 'standard' | 'compact'; fixture?: DesignFixture;
    widths: { source?: number; standardSource?: number; inspector?: number };
    setWidth: (key: 'source' | 'standardSource' | 'inspector', value: number) => void;
    inspectorOpen: boolean; toggleInspector: () => void;
    hasProgram?: boolean;
  } = $props();
  let width = $state(0);
  let view = $state<'Source' | 'Disassembly'>('Source');
  const sourceMin = t['layout.workspaceSourceMin'];
  const inspectorMin = t['layout.workspaceInspectorMin'];
  const circuitMin = t['layout.workspaceCircuitMin'];
  const clamp = (value: number, min: number, max: number) => Math.min(Math.max(min, max), Math.max(min, value));
  const isWide = $derived(layout === 'wide');
  const tracks = $derived((width || 1326) - (isWide ? 24 : 12));
  const inspector = $derived(clamp(widths.inspector ?? Math.round(tracks * 276 / 1302),
    inspectorMin, tracks - circuitMin - sourceMin));
  const centerMin = $derived(isWide ? circuitMin : t['layout.workspacePairCircuitMin']);
  const leftMax = $derived(Math.max(sourceMin, tracks - centerMin - (isWide ? inspector : 0)));
  const key = $derived(isWide ? 'source' : 'standardSource');
  const left = $derived(clamp(widths[key] ?? Math.round(tracks * (isWide ? 316 / 1302 : 0.33)), sourceMin, leftMax));
  const beforeInspector = $derived(tracks - inspector);
</script>

<div class="workspace-grid" data-layout={layout} bind:clientWidth={width}
  style:--left={left + 'px'} style:--inspector={inspector + 'px'}>
  <div class="source-cell panel-cell" id="workspace-source">
    <Panel title="Assembly Editor" kind="dense" titleHidden>
      {#snippet actions()}
        <SelectionTabs label="Source view" options={['Source', 'Disassembly'] as const} value={view}
          onselect={(value) => { view = value; }} />
      {/snippet}
      {#if fixture && view === 'Source'}
        <p class="fixture-caption">DESIGN FIXTURE · loop.s</p>
        <ol class="assembly technical">
          {#each fixture.source as line, i}<li class:sample-selection={i === 3}><code>{line || ' '}</code></li>{/each}
        </ol>
      {:else if !fixture}
        <div hidden={view !== 'Source'}><AssemblyEditor {document} {theme} visible={visible && view === 'Source'} /></div>
        {#if view === 'Disassembly'}<EmptyState title="Disassembly unavailable" detail="Source highlighting requires the actual loaded revision and instruction word." />{/if}
      {:else}
        <EmptyState title={view === 'Source' ? 'No source file' : 'No disassembly'} detail={hasProgram ? 'Source view unavailable' : 'No program loaded'} />
      {/if}
    </Panel>
  </div>
  {#if layout !== 'compact'}
    <div class="workspace-split-primary">
      <ResizeHandle label="Resize source column" controls="workspace-source" size={left}
        min={sourceMin} max={leftMax} onresize={(value) => setWidth(key, value)} />
    </div>
  {/if}
  <div class="instruction-cell panel-cell">
    <Panel title="Instruction Inspector" description="Selected instruction">
      {#if fixture}
        <p class="fixture-caption">DESIGN FIXTURE · Illustrative instruction</p>
        <p class="sample-selection technical">{fixture.instruction}</p>
      {:else}
        <EmptyState title="No instruction selected" />
      {/if}
    </Panel>
  </div>
  <div class="datapath-cell panel-cell">
    <Panel title="Microarchitecture" description="MIPS32 educational five-stage datapath">
      <CircuitSchematic fixture={Boolean(fixture)} />
      <p class={fixture ? 'fixture-caption' : 'caption'}>{fixture ? 'DESIGN FIXTURE · Static signal highlights' : 'Conceptual schematic · Signals unavailable'}</p>
    </Panel>
  </div>
  <div class="timeline-cell panel-cell">
    <Panel title="Pipeline Timeline"><TimelineShell sample={fixture?.source} {hasProgram} /></Panel>
  </div>
  {#if isWide}
    <div class="workspace-split-secondary">
      <ResizeHandle label="Resize datapath and inspector columns" controls="workspace-inspectors"
        size={beforeInspector} min={left + circuitMin} max={tracks - inspectorMin}
        onresize={(value) => setWidth('inspector', tracks - value)} />
    </div>
  {/if}
  {#snippet registers()}
    <Panel title="Register Inspector" description="General-purpose registers">
      {#if fixture}
        <p class="fixture-caption">DESIGN FIXTURE · Register values</p>
        <dl class="register-list technical">
          {#each fixture.registers as value, index}<div><dt>$r{index}</dt><dd>0x{value}</dd></div>{/each}
        </dl>
      {:else}
        <EmptyState title="Register values unavailable" />
      {/if}
    </Panel>
  {/snippet}
  {#snippet performance()}
    <Panel title="Cache and Performance"><MetricsCards values={fixture?.metrics} summary /></Panel>
  {/snippet}
  {#if isWide}
    <div class="registers-cell panel-cell" id="workspace-inspectors">{@render registers()}</div>
    <div class="performance-cell panel-cell">{@render performance()}</div>
  {:else}
    <div class="inspectors-cell">
      <button type="button" class="inspector-toggle" aria-expanded={inspectorOpen}
        aria-controls="workspace-inspectors" onclick={toggleInspector}>
        <span aria-hidden="true">{inspectorOpen ? '▾' : '▸'}</span> Inspectors
      </button>
      <div id="workspace-inspectors" class="inspector-pair" hidden={!inspectorOpen}>
        {@render registers()}{@render performance()}
      </div>
    </div>
  {/if}
</div>
