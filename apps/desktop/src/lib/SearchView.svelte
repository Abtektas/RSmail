<script lang="ts">
  import { typingIn } from './keys';
  import { api, type Hit } from './api';
  import AnswerSlot from './AnswerSlot.svelte';
  import { formatListDate, senderName } from './format';
  import Highlighted from './Highlighted.svelte';
  import { isNavKey, nextIndex } from './listNav';
  import { run, type SearchState } from './searchFlow';
  import { strings } from './strings';
  import { today } from './today';

  let { query, active, onopen }: { query: string; active: boolean; onopen: (h: Hit) => void } = $props();

  let result = $state<SearchState | null>(null);
  let selected = $state(-1);
  const now = $derived(new Date($today));

  $effect(() => {
    const q = query;
    selected = -1;
    run(q, api, (s) => (result = s));
  });

  const all = $derived(result ? [...result.local, ...result.server] : []);

  function onkeydown(e: KeyboardEvent) {
    if (!active || e.metaKey || e.ctrlKey || e.altKey) return;
    if (typingIn(e.target)) return;
    if (isNavKey(e.key)) {
      e.preventDefault();
      selected = nextIndex(selected, e.key, all.length);
      document.getElementById(`hit-${selected}`)?.scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter' && all[selected]) {
      e.preventDefault();
      onopen(all[selected]);
    }
  }
</script>

<svelte:window {onkeydown} />

{#snippet row(h: Hit, i: number)}
  <div
    id="hit-{i}"
    class="res"
    class:sel={i === selected}
    role="button"
    tabindex="-1"
    onclick={() => {
      selected = i;
      onopen(h);
    }}
    onkeydown={() => {}}
  >
    <div class="f">{senderName(h.from)}</div>
    <div class="t">
      <b><Highlighted segments={h.subject} /></b>
      {#if h.snippet.length}<div class="snip"><Highlighted segments={h.snippet} /></div>{/if}
    </div>
    <div class="d tabular">{formatListDate(h.date, now)}</div>
  </div>
{/snippet}

<div class="search" class:hidden={!active}>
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
    background: var(--bg);
    padding: 12px 24px 40px;
  }
  .hidden {
    visibility: hidden;
  }
  .res {
    display: grid;
    grid-template-columns: 180px minmax(0, 1fr) 72px;
    gap: 14px;
    padding: 12px 8px;
    border-bottom: 1px solid var(--line);
    align-items: start;
    border-radius: 6px;
  }
  .res:hover {
    background: var(--hover);
  }
  .res.sel {
    background: var(--sel);
  }
  .f {
    color: var(--ink2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .t b {
    font-weight: 600;
  }
  .snip {
    color: var(--mute);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .d {
    text-align: right;
    color: var(--mute);
    font-size: 13px;
  }
  .sec {
    font-size: 13px;
    color: var(--mute);
    margin: 18px 0 4px;
    font-weight: 600;
  }
  .quiet {
    color: var(--mute);
    margin: 14px 8px;
  }
</style>
