<script lang="ts">
  import { pages, type Page } from './navigation';
  let { active, onselect }: { active: Page; onselect: (page: Page) => void } = $props();
  const buttons: HTMLButtonElement[] = [];

  function move(event: KeyboardEvent, index: number) {
    let target: number;
    if (event.key === 'Home') target = 0;
    else if (event.key === 'End') target = pages.length - 1;
    else if (event.key === 'ArrowDown') target = (index + 1) % pages.length;
    else if (event.key === 'ArrowUp') target = (index + pages.length - 1) % pages.length;
    else return;
    event.preventDefault();
    buttons[target]?.focus();
  }
</script>

<nav class="activity-bar glass" aria-label="Workbench pages">
  {#each pages as page, index (page.id)}
    <div class="activity-item">
      <button bind:this={buttons[index]} type="button" class="nav-button" aria-label={page.label}
        aria-current={active === page.id ? 'page' : undefined} onkeydown={(event) => move(event, index)}
        onclick={() => onselect(page.id)}>
        <span class="nav-icon" aria-hidden="true" style:--icon={'url("' + page.icon + '")'}></span>
      </button>
      <span class="nav-tooltip" aria-hidden="true">{page.label}</span>
    </div>
  {/each}
</nav>
