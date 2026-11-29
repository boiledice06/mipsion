<script lang="ts" generics="T extends string">
  let { label, options, value, onselect }: {
    label: string; options: readonly T[]; value: T; onselect: (value: T) => void;
  } = $props();
</script>

<div class="segments" role="group" aria-label={label}>
  {#each options as option (option)}
    <button type="button" aria-pressed={value === option} onclick={() => onselect(option)}>{option}</button>
  {/each}
</div>
