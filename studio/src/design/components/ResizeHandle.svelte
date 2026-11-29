<script lang="ts">
  import { designTokens as tokens } from '../generated/tokens';
  let { label, controls, orientation = 'vertical', size, min, max, onresize }: {
    label: string; controls: string; orientation?: 'vertical' | 'horizontal';
    size: number; min: number; max: number; onresize: (newSize: number) => void;
  } = $props();
  let drag: { id: number; start: number; size: number } | undefined;
  const coordinate = (event: PointerEvent) => orientation === 'vertical' ? event.clientX : event.clientY;
  const clamp = (value: number) => onresize(Math.min(max, Math.max(min, value)));

  function key(event: KeyboardEvent) {
    const less = orientation === 'vertical' ? 'ArrowLeft' : 'ArrowUp';
    const more = orientation === 'vertical' ? 'ArrowRight' : 'ArrowDown';
    const step = event.shiftKey ? tokens['layout.splitterLargeStep'] : tokens['layout.splitterStep'];
    if (event.key === less) clamp(size - step);
    else if (event.key === more) clamp(size + step);
    else if (event.key === 'Home') clamp(min);
    else if (event.key === 'End') clamp(max);
    else return;
    event.preventDefault();
  }
</script>
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (The WAI-ARIA window splitter is a focusable separator with arrow keys.) -->
<div
  role="separator" tabindex="0" class="resize-handle" data-orientation={orientation}
  aria-label={label} aria-controls={controls} aria-orientation={orientation}
  aria-valuemin={Math.round(min)} aria-valuemax={Math.round(max)} aria-valuenow={Math.round(size)}
  onkeydown={key}
  onpointerdown={(event) => {
    if (event.button !== 0) return;
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag = { id: event.pointerId, start: coordinate(event), size };
  }}
  onpointermove={(event) => {
    if (drag?.id === event.pointerId) clamp(drag.size + coordinate(event) - drag.start);
  }}
  onlostpointercapture={() => { drag = undefined; }}
></div>
