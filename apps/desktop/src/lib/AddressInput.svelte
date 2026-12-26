<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type AccountNo } from './api';
  import { addressParts, isAddress } from './compose';
  import Icon from './Icon.svelte';
  import { shownAddress } from './linkTarget';

  let {
    account,
    label,
    value = $bindable([]),
    onchange,
    autofocus = false,
  }: {
    /** Whose contacts to suggest. */
    account: AccountNo;
    label: string;
    value?: string[];
    onchange?: (v: string[]) => void;
    /** Start typing here when the field appears. */
    autofocus?: boolean;
  } = $props();

  let input: HTMLInputElement;
  onMount(() => {
    if (autofocus) input.focus();
  });

  function set(v: string[]) {
    value = v;
    onchange?.(v);
  }

  let text = $state('');
  let invalid = $state(false);
  let suggestions = $state<string[]>([]);
  let active = $state(-1);
  let asked = 0;
  const id = `addr-${Math.random().toString(36).slice(2)}`;

  function commit(raw: string): boolean {
    const a = raw.trim().replace(/,$/, '').trim();
    if (a === '') return true;
    if (!isAddress(a)) {
      invalid = true;
      return false;
    }
    set([...value, a]);
    text = '';
    invalid = false;
    suggestions = [];
    active = -1;
    return true;
  }

  async function oninput() {
    invalid = false;
    active = -1;
    const prefix = text.trim();
    const n = ++asked;
    if (prefix === '') {
      suggestions = [];
      return;
    }
    const got = await api.addressSuggestions(account, prefix).catch(() => []);
    if (n === asked) suggestions = got.filter((s) => !value.includes(s));
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' && suggestions.length > 0) {
      e.preventDefault();
      active = Math.min(active + 1, suggestions.length - 1);
    } else if (e.key === 'ArrowUp' && suggestions.length > 0) {
      e.preventDefault();
      active = Math.max(active - 1, -1);
    } else if (e.key === 'Enter' || e.key === ',' || e.key === 'Tab') {
      const pick = active >= 0 ? suggestions[active] : text;
      if (pick.trim() === '' && e.key === 'Tab') return;
      if (e.key !== 'Tab' || pick.trim() !== '') e.preventDefault();
      commit(pick);
    } else if (e.key === 'Backspace' && text === '' && value.length > 0) {
      set(value.slice(0, -1));
    } else if (e.key === 'Escape') {
      // Unhandled, Escape closes the composer: not while a menu is open or
      // the typed text is no address yet, which closing would lose.
      if (suggestions.length > 0) {
        e.preventDefault();
        suggestions = [];
        active = -1;
      } else if (!commit(text)) e.preventDefault();
    }
  }

  function remove(i: number) {
    set(value.filter((_, j) => j !== i));
  }
</script>

<!-- bdi: a bidi control in the name must not reorder the address. -->
{#snippet who(a: string)}
  {const { name, address } = $derived(addressParts(a))}
  {#if name}<bdi>{name}</bdi>{' '}<bdi>&lt;{shownAddress(address)}&gt;</bdi>{:else}<bdi>{shownAddress(address)}</bdi>{/if}
{/snippet}

<div class="field">
  <label for={id}>{label}</label>
  <ul class="chips">
    {#each value as a, i (a + i)}
      <li class={['chip', { bad: !isAddress(a) }]}>
        <span>{@render who(a)}</span>
        <button type="button" aria-label={`Remove ${a}`} onclick={() => remove(i)}><Icon name="close" /></button>
      </li>
    {/each}
  </ul>
  <input
    {id}
    bind:this={input}
    bind:value={text}
    {oninput}
    {onkeydown}
    onblur={() => commit(text)}
    aria-invalid={invalid}
    autocomplete="off"
    spellcheck="false"
  />
  {#if suggestions.length > 0}
    <div class="menu" role="listbox" aria-label={label}>
      {#each suggestions as s, i (s)}
        <button
          type="button"
          role="option"
          aria-selected={i === active}
          class={{ active: i === active }}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => commit(s)}>{@render who(s)}</button
        >
      {/each}
    </div>
  {/if}
</div>

<style>
  .field {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }
  label {
    color: var(--mute);
    font-size: 13px;
    min-width: 28px;
  }
  .chips {
    display: contents;
    list-style: none;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px 4px 1px 8px;
    border-radius: 12px;
    background: var(--field);
    font-size: 13px;
  }
  .chip.bad {
    color: var(--warn);
    background: var(--warnbg);
  }
  .chip button {
    border: 0;
    background: none;
    color: var(--mute);
    font: inherit;
    display: grid;
    padding: 4px;
  }
  .chip :global(svg) {
    width: 11px;
    height: 11px;
  }
  input {
    flex: 1;
    min-width: 120px;
    border: 0;
    outline: none;
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: 14px;
  }
  input[aria-invalid='true'] {
    color: var(--warn);
  }
  .menu {
    position: absolute;
    top: 100%;
    left: 28px;
    z-index: 5;
    display: flex;
    flex-direction: column;
    min-width: 240px;
    padding: 4px 0;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.12);
  }
  .menu button {
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: 13px;
    text-align: left;
    padding: 4px 12px;
  }
  .menu button.active,
  .menu button:hover {
    background: var(--sel);
  }
</style>
