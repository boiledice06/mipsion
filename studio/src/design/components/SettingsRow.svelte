<script lang="ts">
  import type { Snippet } from 'svelte';
  let { title, children }: { title: string; children?: Snippet } = $props();
</script>
<div class="settings-row">
  <span>{title}</span>
  {#if children}{@render children()}{:else}<span class="unavailable">Unavailable</span>{/if}
</div>
