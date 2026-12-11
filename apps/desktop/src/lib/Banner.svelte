<script lang="ts">
  import type { Snippet } from 'svelte';

  let { children }: { children: Snippet } = $props();
</script>

<div class="banner" role="status">{@render children()}</div>

<style>
  .banner {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 20px;
    background: var(--warnbg);
    color: var(--ink);
    border-bottom: 1px solid var(--line);
    font-size: 14px;
  }
  .banner :global(button) {
    margin-left: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    padding: 3px 10px;
  }
</style>
