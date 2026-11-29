<script lang="ts">
  import type { Snippet } from 'svelte';
  let { title, description, kind = 'glass', titleHidden = false, children, actions }: {
    title: string; description?: string; kind?: 'glass' | 'dense'; titleHidden?: boolean;
    children: Snippet; actions?: Snippet;
  } = $props();
</script>

<section aria-label={title} class="panel" class:dense={kind === 'dense'}>
  <header class="panel-header">
    <div class:visually-hidden={titleHidden}><h2>{title}</h2>{#if description}<p>{description}</p>{/if}</div>
    {#if actions}<div class="panel-actions">{@render actions()}</div>{/if}
  </header>
  <div class="panel-content">{@render children()}</div>
</section>
