<script lang="ts">
  import paths from '../design/assets/circuit/figma-datapath.json';

  let { fixture = false }: { fixture?: boolean } = $props();
  const stages = [['IF', 17], ['ID', 205], ['EX', 332], ['MEM', 430], ['WB', 552]] as const;
  const labels = [
    ['MUX', 8, 104], ['PC', 21, 146], ['PC + 4', 77, 56], ['I-cache', 74, 130],
    ['IF/ID', 148, 66], ['Control', 191, 58], ['Registers', 193, 133],
    ['Sign extend', 192, 228], ['ID/EX', 271, 66], ['Branch target', 316, 59],
    ['ALU', 346, 152], ['ALU control', 309, 248], ['EX/MEM', 371, 70],
    ['D-cache', 426, 126], ['MEM/WB', 491, 66], ['WB MUX', 540, 196],
    ['Writeback bus', 385, 302], ['Forwarding routes', 306, 322],
  ] as const;
  function paint(role: string | undefined) {
    if (!role || role === 'none') return role;
    if (role === 'node') return 'var(--material-opaque-dense)';
    if (role === 'highlightNode') return fixture ? 'var(--material-opaque-surface)' : 'var(--material-opaque-dense)';
    if (role === 'highlight') return fixture ? 'var(--signal-operand-a)' : 'var(--semantic-secondary)';
    if (role === 'control') return 'var(--signal-control)';
    if (role === 'forwarding') return 'var(--signal-wait)';
    return 'var(--semantic-muted)';
  }
</script>

<div class="schematic well">
  <svg viewBox="0 0 680 350" role="img" aria-label={fixture ? 'Design fixture: static datapath' : 'Conceptual MIPS datapath topology without observations'}>
    {#each paths as path}
      <path d={path.d} fill={paint(path.fill) ?? 'none'} stroke={paint(path.stroke)}
        fill-opacity={path['fill-opacity']} stroke-width={path['stroke-width']}
        stroke-opacity={path['stroke-opacity']} stroke-linecap={path['stroke-linecap'] as 'round' | undefined}
        stroke-linejoin={path['stroke-linejoin'] as 'round' | undefined} />
    {/each}
    {#each stages as [label, x]}
      <text class="schematic-stage" x={x} y="18" data-stage={label.toLowerCase()}>{label}</text>
    {/each}
    {#each labels as [label, x, y]}
      <text class="schematic-label" {x} {y}>{label}</text>
    {/each}
  </svg>
</div>
