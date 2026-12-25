<script lang="ts">
  import { tick } from 'svelte';
  import { typingIn } from './keys';
  import { command, linux } from './platform';
  import { strings } from './strings';

  let {
    value = $bindable(''),
    onsubmit,
    onescape,
    onsummon,
  }: {
    value?: string;
    onsubmit?: (q: string) => void;
    onescape?: () => void;
    /** The shortcut was pressed: uncover the field if something is over it. */
    onsummon?: () => void;
  } = $props();
  let input: HTMLInputElement;
  let focused = $state(false);

  async function onkeydown(e: KeyboardEvent) {
    if ((command(e) && e.key === 'k') || (e.key === '/' && !typingIn(e.target) && !e.metaKey && !e.ctrlKey)) {
      e.preventDefault();
      onsummon?.();
      await tick();
      input.focus();
      input.select();
    }
  }
</script>

<svelte:window {onkeydown} />

<header data-tauri-drag-region>
  <form
    class="search"
    class:on={focused}
    onsubmit={(e) => {
      e.preventDefault();
      if (value.trim()) onsubmit?.(value.trim());
    }}
  >
    <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg>
    <input
      bind:this={input}
      bind:value
      placeholder={strings.searchPlaceholder}
      aria-label={strings.searchPlaceholder}
      spellcheck="false"
      autocomplete="off"
      onfocus={() => (focused = true)}
      onblur={() => (focused = false)}
      onkeydown={(e) => {
        if (e.key !== 'Escape') return;
        e.preventDefault();
        input.blur();
        onescape?.();
      }}
    />
    <span class="kbd">{focused ? 'esc' : linux ? 'Ctrl K' : '⌘K'}</span>
  </form>
</header>

<style>
  header {
    flex: none;
    padding: 10px 14px 6px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 36px;
    padding: 0 10px 0 12px;
    border-radius: 9px;
    background: var(--field);
    color: var(--mute);
  }
  .search.on {
    background: var(--bg);
    color: var(--ink);
    box-shadow: 0 0 0 2px var(--acc);
  }
  svg {
    flex: none;
    width: 15px;
    height: 15px;
    stroke: currentColor;
    fill: none;
    stroke-width: 2.2;
    stroke-linecap: round;
  }
  input {
    flex: 1;
    border: 0;
    outline: 0;
    background: transparent;
    font: inherit;
    color: var(--ink);
    padding: 2px 0;
  }
  input::placeholder {
    color: var(--mute);
    opacity: 1;
  }
  .kbd {
    flex: none;
    font-size: 12px;
    color: var(--mute);
  }
</style>
