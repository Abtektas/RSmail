<script lang="ts">
  import type { Snippet } from 'svelte';

  /** One setting: what it is on the left, its control on the right. The control names `id` as its label. */
  let { id, name, note, children }: { id?: string; name: string; note?: string; children?: Snippet } = $props();
</script>

<div class="row">
  <div class="about">
    <div class="name" {id}>{name}</div>
    {#if note}<div class="note">{note}</div>{/if}
  </div>
  {#if children}<div class="control">{@render children()}</div>{/if}
</div>

<style>
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 24px;
    min-height: 56px;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
  }
  .about {
    flex: 1 1 220px;
    overflow-wrap: anywhere;
  }
  .name {
    font-weight: 600;
  }
  .note {
    color: var(--mute);
    font-size: 13px;
  }
  .control {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    max-width: 100%;
  }
  .control :global(select),
  .control :global(.plain) {
    max-width: 100%;
    height: 32px;
    padding: 0 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--bg);
    color: var(--ink);
    font: inherit;
    font-size: 13px;
  }
  .control :global(.plain:hover:not(:disabled)) {
    background: var(--hover);
  }
  .control :global(.plain:disabled) {
    color: var(--mute);
  }
</style>
