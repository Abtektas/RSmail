<script lang="ts">
  import { onDestroy } from 'svelte';
  import { focusSelected, inOverlay, onOwnButton, typingIn } from './keys';
  import { api, type Hit, type Id } from './api';
  import AnswerSlot from './AnswerSlot.svelte';
  import Avatar from './Avatar.svelte';
  import { formatListDate, senderName } from './format';
  import Highlighted from './Highlighted.svelte';
  import { isNavKey, nextIndex } from './listNav';
  import { run, type SearchState } from './searchFlow';
  import { soon } from './soon';
  import { strings } from './strings';
  import { today } from './today';

  let {
    query,
    active,
    keys = true,
    follow = false,
    openId = null,
    onopen,
  }: {
    query: string;
    active: boolean;
    /** False while the arrow keys belong to what is beside the results. */
    keys?: boolean;
    /** The reading pane is beside the results: moving with the keys opens the mail. */
    follow?: boolean;
    /** The thread in the reading pane. */
    openId?: Id | null;
    onopen: (h: Hit) => void;
  } = $props();

  let scroller = $state<HTMLDivElement | null>(null);
  const opening = soon();
  onDestroy(opening.cancel);
  // What the reading pane shows now was chosen later than the pending mail.
  $effect(() => {
    openId;
    keys;
    opening.cancel();
  });

  function openHit(h: Hit) {
    opening.cancel();
    onopen(h);
  }

  let result = $state<SearchState | null>(null);
  let selected = $state(-1);
  const now = $derived(new Date($today));

  $effect(() => {
    const q = query;
    selected = -1;
    opening.cancel();
    run(q, api, (s) => (result = s));
  });

  const all = $derived(result ? [...result.local, ...result.server] : []);

  function onkeydown(e: KeyboardEvent) {
    if (!active || !keys || e.metaKey || e.ctrlKey || e.altKey) return;
    if (typingIn(e.target) || inOverlay(e.target)) return;
    if (isNavKey(e.key)) {
      e.preventDefault();
      const before = selected;
      selected = nextIndex(selected, e.key, all.length);
      void focusSelected(scroller);
      const h = all[selected];
      if (follow && h && selected !== before) opening.run(() => onopen(h));
      document.getElementById(`hit-${selected}`)?.scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter' && all[selected] && !onOwnButton(e.target)) {
      e.preventDefault();
      openHit(all[selected]);
    }
  }
</script>

<svelte:window {onkeydown} />

{#snippet row(h: Hit, i: number)}
  <button
    id="hit-{i}"
    class={['open', { sel: i === selected }]}
    tabindex={i === selected || (selected < 0 && i === 0) ? 0 : -1}
    aria-current={i === selected ? 'true' : undefined}
    onclick={() => {
      selected = i;
      openHit(h);
    }}
  >
    <Avatar sender={h.from} />
    <span class="text">
      <span class="line">
        <span class="f">{senderName(h.from)}</span>
        <span class="d tabular">{formatListDate(h.date, now)}</span>
      </span>
      <span class="s"><Highlighted segments={h.subject} /></span>
      {#if h.snippet.length}<span class="snip"><Highlighted segments={h.snippet} /></span>{/if}
    </span>
  </button>
{/snippet}

<div class={['search', { hidden: !active }]} bind:this={scroller}>
  <AnswerSlot />
  {#if result}
    {#if result.localPending}
      <p class="quiet">{strings.searching}</p>
    {/if}
    {#each result.local as h, i (h.thrid)}
      {@render row(h, i)}
    {/each}
    {#if !result.localPending && result.local.length === 0 && !result.serverPending && result.server.length === 0}
      <p class="quiet">{result.serverFailed ? strings.noResults : strings.noResultsAnywhere}</p>
      {#if !/\bin:/i.test(query)}<p class="quiet">{strings.searchLeavesOut}</p>{/if}
    {/if}
    {#if result.server.length || result.serverPending}
      <div class="sec">{strings.fromGmail}</div>
    {/if}
    {#each result.server as h, i (h.thrid)}
      {@render row(h, result.local.length + i)}
    {/each}
    {#if result.serverPending}
      <p class="quiet">{strings.searchingGmail}</p>
    {/if}
    {#if result.serverFailed && (result.local.length > 0)}
      <p class="quiet">{strings.serverFailed}</p>
    {/if}
  {/if}
</div>

<style>
  .search {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    background: var(--list);
    padding: 6px 8px 24px;
  }
  .hidden {
    visibility: hidden;
  }
  .open {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    border: 0;
    border-radius: 10px;
    background: transparent;
    text-align: left;
  }
  .open:hover {
    background: var(--hover);
  }
  .open.sel {
    background: var(--sel);
  }
  .text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .f,
  .s,
  .snip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .f {
    flex: 1;
  }
  .s {
    font-size: 13.5px;
    font-weight: 600;
  }
  .snip {
    font-size: 13px;
    color: var(--mute);
  }
  .d {
    flex: none;
    font-size: 12px;
    color: var(--mute);
  }
  .sel .snip,
  .sel .d {
    color: var(--ink2);
  }
  .sec {
    margin: 16px 12px 4px;
    font-size: 12px;
    font-weight: 600;
    color: var(--mute);
  }
  .quiet {
    margin: 12px;
    color: var(--mute);
  }
</style>
