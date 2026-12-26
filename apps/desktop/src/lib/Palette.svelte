<script lang="ts" module>
  export interface PaletteItem {
    id: string;
    title: string;
    /** Where it belongs, or its key. */
    hint?: string;
    run: () => void;
  }

  /** Every word of `query` must be in the title or the hint. */
  export function matching(items: PaletteItem[], query: string): PaletteItem[] {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return items.filter((i) => {
      const text = `${i.title} ${i.hint ?? ''}`.toLowerCase();
      return words.every((w) => text.includes(w));
    });
  }
</script>

<script lang="ts">
  import { strings } from './strings';

  let { items, onclose }: { items: PaletteItem[]; onclose: () => void } = $props();

  let query = $state('');
  let at = $state(0);
  let dialog: HTMLDialogElement;
  let list = $state<HTMLElement>();
  const found = $derived(matching(items, query));

  function modal(node: HTMLDialogElement) {
    dialog = node;
    node.showModal();
  }

  function choose(item: PaletteItem | undefined) {
    if (!item) return;
    // Closed first: that gives the focus back to where it was.
    dialog.close();
    item.run();
  }

  function move(to: number) {
    if (!found.length) return;
    at = (to + found.length) % found.length;
    list?.children[at]?.scrollIntoView({ block: 'nearest' });
  }

  // Keys belong to the list while it is open; no view behind it sees one.
  $effect(() => {
    const onkey = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.isComposing) return;
      if (e.key === 'ArrowDown') move(at + 1);
      else if (e.key === 'ArrowUp') move(at - 1);
      else if (e.key === 'Enter') choose(found[at]);
      else if (e.key === 'Escape') dialog.close();
      else return;
      e.preventDefault();
    };
    window.addEventListener('keydown', onkey, true);
    return () => window.removeEventListener('keydown', onkey, true);
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  {@attach modal}
  aria-label={strings.commands.title}
  {onclose}
  onclick={(e) => e.target === dialog && dialog.close()}
>
  <div class="box">
    <!-- svelte-ignore a11y_autofocus -->
    <input
      autofocus
      bind:value={query}
      oninput={() => (at = 0)}
      placeholder={strings.commands.placeholder}
      aria-label={strings.commands.placeholder}
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-list"
      aria-activedescendant={found[at] ? `palette-${found[at].id}` : undefined}
      spellcheck="false"
      autocomplete="off"
    />
    <ul id="palette-list" role="listbox" aria-label={strings.commands.title} bind:this={list}>
      {#each found as item, i (item.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li id="palette-{item.id}" role="option" aria-selected={i === at} onclick={() => choose(item)}>
          <span><bdi>{item.title}</bdi></span>
          {#if item.hint}<small>{item.hint}</small>{/if}
        </li>
      {/each}
    </ul>
    {#if !found.length}<p>{strings.commands.none}</p>{/if}
  </div>
</dialog>

<style>
  dialog {
    width: min(560px, calc(100vw - 40px));
    margin: 12vh auto auto;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--bg);
    color: var(--ink);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  input {
    width: 100%;
    height: 48px;
    padding: 0 16px;
    border: 0;
    border-bottom: 1px solid var(--line);
    outline: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: 16px;
  }
  input::placeholder {
    color: var(--mute);
  }
  ul {
    max-height: 50vh;
    margin: 0;
    padding: 6px;
    overflow-y: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 34px;
    padding: 4px 10px;
    border-radius: 7px;
  }
  li:hover {
    background: var(--hover);
  }
  li[aria-selected='true'] {
    background: var(--accbg);
    color: var(--accink);
  }
  li span {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  small {
    font-size: 12px;
    color: var(--mute);
  }
  li[aria-selected='true'] small {
    color: inherit;
  }
  p {
    margin: 0;
    padding: 4px 16px 16px;
    color: var(--mute);
  }
</style>
