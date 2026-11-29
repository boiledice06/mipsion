<script lang="ts">
  const title = 'Architecture Studio';
</script>

<header class="title-bar">
  <div class="identity">
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path d="M12 1.5 22.5 12 12 22.5 1.5 12 12 1.5Z" stroke="currentColor" stroke-width="1.5"/>
      <path d="M12 7 17 12 12 17 7 12 12 7Z" fill="currentColor"/>
    </svg>
    <span class="brand">MIPSion</span>
    <h1>{title}</h1>
  </div>
  <button type="button" class="command-search" disabled title="Command search is unavailable">
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <circle cx="10.5" cy="10.5" r="5.5" stroke="currentColor" stroke-width="1.5"/>
      <path d="m15 15 5 5" stroke="currentColor" stroke-width="1.5"/>
    </svg>
    Command search <span class="search-status">Unavailable</span>
  </button>
</header>
