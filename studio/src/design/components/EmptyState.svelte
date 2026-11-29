<script lang="ts">
  let { title, detail, inset = false }: { title: string; detail?: string; inset?: boolean } = $props();
</script>

<div class="empty-state" class:well={inset}>
  <p>{title}</p>
  {#if detail}<p>{detail}</p>{/if}
</div>
