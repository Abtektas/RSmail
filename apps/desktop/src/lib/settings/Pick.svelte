<script lang="ts" generics="T extends string | number">
  import Row from './Row.svelte';

  /** A setting with a few choices, all in sight. */
  let {
    id,
    name,
    note,
    value,
    options,
    onpick,
  }: {
    id: string;
    name: string;
    note?: string;
    value: T;
    options: [T, string][];
    onpick: (value: T) => void;
  } = $props();
</script>

<Row {id} {name} {note}>
  <div class="options" role="group" aria-labelledby={id}>
    {#each options as [option, label] (option)}
      <button aria-pressed={option === value} onclick={() => onpick(option)}>{label}</button>
    {/each}
  </div>
</Row>

<style>
  .options {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 3px;
    border-radius: 10px;
    background: var(--field);
    font-size: 13px;
  }
  button {
    height: 28px;
    padding: 0 12px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
  }
  button[aria-pressed='true'] {
    background: var(--bg);
    color: var(--ink);
    font-weight: 600;
  }
</style>
