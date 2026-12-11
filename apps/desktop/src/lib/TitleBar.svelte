<script lang="ts">
  import { strings } from './strings';

  let { value = $bindable(''), onsubmit }: { value?: string; onsubmit?: (q: string) => void } = $props();
  let input: HTMLInputElement;
  let focused = $state(false);

  function onkeydown(e: KeyboardEvent) {
    if (e.metaKey && e.key === 'k') {
      e.preventDefault();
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
      onsubmit?.(value);
    }}
  >
    <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg>
    <input
      bind:this={input}
      bind:value
      placeholder={strings.searchPlaceholder}
      spellcheck="false"
      autocomplete="off"
      onfocus={() => (focused = true)}
      onblur={() => (focused = false)}
      onkeydown={(e) => e.key === 'Escape' && input.blur()}
    />
    <span class="kbd">{focused ? 'esc' : '⌘K'}</span>
  </form>
</header>

<style>
  header {
    grid-area: top;
    display: flex;
    align-items: center;
    height: 52px;
    padding: 0 16px 0 88px; /* room for the traffic lights */
    border-bottom: 1px solid var(--line);
    background: var(--bg);
  }
  .search {
    flex: 1;
    max-width: 660px;
    margin: 0 auto;
    display: flex;
    align-items: center;
    gap: 10px;
    background: var(--field);
    border-radius: 10px;
    padding: 6px 12px;
    color: var(--mute);
  }
  .search.on {
    background: var(--bg);
    color: var(--ink);
    box-shadow: 0 0 0 2px var(--acc);
  }
  svg {
    flex: none;
    width: 16px;
    height: 16px;
    stroke: currentColor;
    fill: none;
    stroke-width: 2;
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
  }
  .kbd {
    font-size: 12px;
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 1px 7px;
    color: var(--mute);
    flex: none;
  }
</style>
