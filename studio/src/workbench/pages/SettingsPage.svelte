<script lang="ts">
  import Panel from '../../design/components/Panel.svelte';
  import SettingsRow from '../../design/components/SettingsRow.svelte';
  import { themeNames, type ThemeName } from '../../design/generated/tokens';
  import type { Preferences } from '../preferences';

  let { preferences, change }: { preferences: Preferences; change: (value: Preferences) => void } = $props();
  const categories = ['Engine', 'Cache configuration', 'Appearance', 'Motion & accessibility',
    'Editor', 'About'] as const;
  const labels: Record<ThemeName, string> = {
    'glass-dark': 'Glass Dark', 'solid-dark': 'Solid Dark', 'high-contrast': 'High Contrast',
  };
  let active = $state<(typeof categories)[number]>('Engine');
</script>
<div class="page-grid settings-page">
  <div class="primary panel-cell">
    <Panel title="Settings" description="Preferences">
      <div class="settings-categories" role="group" aria-label="Settings categories">
        {#each categories as category}
          <button type="button" aria-pressed={active === category} onclick={() => { active = category; }}>{category}</button>
        {/each}
      </div>
    </Panel>
  </div>
  <div class="side panel-cell">
    <Panel title={active} description={active === 'Engine' ? 'Engine controls unavailable' : undefined}>
      <div class="settings-stack">
        {#if active === 'Engine'}
          {#each ['Execution engine', 'ISA configuration', 'Forwarding', 'History', 'Renderer',
            'Automatic stage focus', 'Animation speed'] as title}<SettingsRow {title} />{/each}
        {:else if active === 'Cache configuration'}
          {#each ['Instruction cache', 'Data cache', 'Replacement policy'] as title}<SettingsRow {title} />{/each}
        {:else if active === 'Appearance'}
          <SettingsRow title="Theme">
            <select aria-label="Theme" value={preferences.theme} onchange={(event) => {
              const theme = themeNames.find((name) => name === event.currentTarget.value);
              if (theme) change({ ...preferences, theme });
            }}>
              {#each themeNames as name}<option value={name}>{labels[name]}</option>{/each}
            </select>
          </SettingsRow>
          <SettingsRow title="Editor color theme" />
        {:else if active === 'Motion & accessibility'}
          <SettingsRow title="Reduced Motion">
            <label class="check-setting"><input type="checkbox" aria-label="Reduced Motion" checked={preferences.reducedMotion}
              onchange={(event) => change({ ...preferences, reducedMotion: event.currentTarget.checked })} /> Reduce interface motion</label>
          </SettingsRow>
          <p class="caption">The Workbench also follows your system motion preference.</p>
        {:else if active === 'Editor'}
          <SettingsRow title="Assembly editor" /><SettingsRow title="Source mapping" />
        {:else}
          <SettingsRow title="MIPSion Architecture Studio"><span>Workbench Shell</span></SettingsRow>
          <SettingsRow title="Core"><span class="technical">v0.8.1</span></SettingsRow>
        {/if}
      </div>
    </Panel>
  </div>
</div>
