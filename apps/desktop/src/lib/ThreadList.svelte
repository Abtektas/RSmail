<script lang="ts">
  import { untrack } from 'svelte';
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { api, scopeOf, type ActionName, type Counts, type Thread, type View } from './api';
  import { menuActions, performReporting, rowActions } from './actions';
  import RowMenu from './RowMenu.svelte';
  import { formatListDate, senderNames } from './format';
  import { isNavKey, nextAfterRemoval, nextIndex } from './listNav';
  import { strings } from './strings';

  const PAGE = 100;
  const ROW = 44;

  let {
    view,
    counts,
    changed,
    active,
    onview,
    onopen,
  }: {
    view: View;
    counts: Counts | null;
    /** Bumped on `threads-changed`. */
    changed: number;
    /** False while a thread is open over the list. */
    active: boolean;
    onview: (v: View) => void;
    onopen: (t: Thread) => void;
  } = $props();

  let rows = $state<Thread[]>([]);
  let done = $state(false);
  let loading = false;
  let selected = $state(-1);
  let scroller = $state<HTMLDivElement | null>(null);
  let now = $state(new Date());
  let generation = 0;

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scroller,
    estimateSize: () => ROW,
    overscan: 12,
  });

  $effect(() => {
    const count = rows.length;
    const el = scroller;
    untrack(() => $virtualizer.setOptions({ count, getScrollElement: () => el }));
  });

  async function loadMore() {
    if (loading || done) return;
    loading = true;
    const gen = generation;
    const last = rows.at(-1);
    try {
      const page = await api.listThreads(view, last ? { lastDate: last.lastDate, thrid: last.thrid } : null, PAGE);
      if (gen !== generation) return;
      rows = rows.concat(page);
      done = page.length < PAGE;
    } finally {
      loading = false;
    }
  }

  // A new view starts from the top.
  $effect(() => {
    view;
    untrack(() => {
      generation++;
      rows = [];
      done = false;
      loading = false;
      selected = -1;
      scroller?.scrollTo(0, 0);
      loadMore();
    });
  });

  // New or changed mail: re-read from the top through what is on screen,
  // so moved and new threads land in the right place.
  $effect(() => {
    if (changed === 0) return;
    untrack(refetchVisible);
  });

  function refetchVisible() {
    const items = $virtualizer.getVirtualItems();
    const lastVisible = items.at(-1)?.index ?? 0;
    const n = Math.max(PAGE, Math.min(rows.length, lastVisible + 50));
    const keep = rows[selected]?.thrid;
    const gen = ++generation;
    api.listThreads(view, null, n).then((fresh) => {
      if (gen !== generation) return;
      rows = fresh;
      done = fresh.length < n;
      now = new Date();
      if (keep) selected = fresh.findIndex((t) => t.thrid === keep);
    });
  }

  // Page in when the visible range nears the end.
  $effect(() => {
    const last = $virtualizer.getVirtualItems().at(-1);
    const n = rows.length;
    if (last && last.index >= n - 20) untrack(loadMore);
  });

  function onkeydown(e: KeyboardEvent) {
    if (!active || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
    if (isNavKey(e.key)) {
      e.preventDefault();
      selected = nextIndex(selected, e.key, rows.length);
      if (selected >= 0) $virtualizer.scrollToIndex(selected, { align: 'auto' });
    } else if (e.key === 'Enter' && rows[selected]) {
      e.preventDefault();
      onopen(rows[selected]);
    }
  }

  // Icon shapes (24x24, stroke) per action.
  const ICONS: Record<ActionName, string[]> = {
    archive: ['M3 5h18v4H3z', 'M5 9v10h14V9', 'M10 13h4'],
    trash: ['M4 7h16', 'M9 7V4h6v3', 'M6 7l1 13h10l1-13'],
    mark_read: ['M3 7l9 6 9-6', 'M3 7v11h18V7', 'M3 7l9-4 9 4'],
    mark_unread: ['M3 6h18v12H3z', 'M3 6l9 7 9-7'],
    spam: ['M8 3h8l5 5v8l-5 5H8l-5-5V8z', 'M12 8v5', 'M12 16.5v.5'],
    not_spam: ['M5 12l5 5 9-10'],
    restore: ['M4 12a8 8 0 1 0 3-6.2', 'M4 4v5h5'],
    delete_forever: ['M5 5l14 14', 'M19 5L5 19'],
  };

  const scope = $derived(scopeOf(view));
  const REMOVING: ActionName[] = ['archive', 'trash', 'spam', 'restore', 'not_spam'];

  let menu = $state<{ x: number; y: number; thread: Thread } | null>(null);

  async function act(t: Thread, action: ActionName) {
    menu = null;
    const ok = await performReporting(t.thrid, scope, action, t.subject || strings.noSubject);
    if (!ok) return;
    if (action === 'mark_read' || action === 'mark_unread') {
      rows = rows.map((r) => (r.thrid === t.thrid ? { ...r, unread: action === 'mark_unread' } : r));
    } else if (REMOVING.includes(action)) {
      // delete_forever waits for `threads-changed`: the user may have cancelled the dialog.
      const keep = rows[selected]?.thrid;
      const next = nextAfterRemoval(rows, t.thrid, selected);
      rows = rows.filter((r) => r.thrid !== t.thrid);
      selected = keep === t.thrid ? next : keep ? rows.findIndex((r) => r.thrid === keep) : selected;
    }
  }

  function oncontextmenu(e: MouseEvent, t: Thread) {
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY, thread: t };
  }

  const inbox = $derived(view === 'primary' || view === 'promotions');
</script>

<svelte:window {onkeydown} />

<div class="list" class:hidden={!active}>
  {#if inbox}
    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={view === 'primary'} class:cur={view === 'primary'} onclick={() => onview('primary')}>
        {strings.views.primary}
      </button>
      <button
        role="tab"
        aria-selected={view === 'promotions'}
        class:cur={view === 'promotions'}
        onclick={() => onview('promotions')}
      >
        {strings.views.promotions}
        {#if counts?.promotions}<small class="tabular">{counts.promotions}</small>{/if}
      </button>
    </div>
  {/if}
  <div class="scroll" bind:this={scroller}>
    {#if done && rows.length === 0}
      <p class="empty">{strings.emptyView}</p>
    {/if}
    <div class="inner" style:height="{$virtualizer.getTotalSize()}px">
      {#each $virtualizer.getVirtualItems() as item (rows[item.index]?.thrid ?? item.key)}
        {@const t = rows[item.index]}
        {#if t}
          <div
            class="row"
            class:u={t.unread}
            class:sel={item.index === selected}
            style:transform="translateY({item.start}px)"
            role="button"
            tabindex="-1"
            onclick={() => {
              selected = item.index;
              onopen(t);
            }}
            onkeydown={() => {}}
            oncontextmenu={(e) => oncontextmenu(e, t)}
          >
            {#if t.unread}<span class="dot" aria-label="Unread"></span>{/if}
            <div class="f">
              {senderNames(t.participants)}{#if t.messageCount > 1}<span class="n tabular">{t.messageCount}</span>{/if}
            </div>
            <div class="s">
              <b>{t.subject || strings.noSubject}</b>{#if t.snippet}<span class="snip">{' — '}{t.snippet}</span>{/if}
            </div>
            <div class="acts">
              {#each rowActions(scope, t.unread) as a (a)}
                <button
                  class="ic"
                  title={strings.actionTips[a]}
                  aria-label={strings.actionTips[a]}
                  onclick={(e) => {
                    e.stopPropagation();
                    act(t, a);
                  }}
                >
                  <svg viewBox="0 0 24 24" aria-hidden="true">{#each ICONS[a] as d}<path {d} />{/each}</svg>
                </button>
              {/each}
            </div>
            <div class="d tabular">
              {#if t.hasAttachments}<svg class="clip" viewBox="0 0 24 24" aria-label="Attachment"
                  ><path d="m21 11-8.6 8.6a5 5 0 0 1-7-7L14 4a3.3 3.3 0 0 1 4.7 4.7L10 17.3a1.7 1.7 0 0 1-2.3-2.3l8-8" /></svg
                >{/if}{formatListDate(t.lastDate, now)}
            </div>
          </div>
        {/if}
      {/each}
    </div>
  </div>
</div>

{#if menu}
  {@const m = menu}
  <RowMenu
    x={m.x}
    y={m.y}
    actions={menuActions(scope, m.thread.unread)}
    onpick={(a) => act(m.thread, a)}
    onclose={() => (menu = null)}
  />
{/if}

<style>
  .list {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .hidden {
    visibility: hidden; /* keeps the scroll position under an open thread */
  }
  .tabs {
    display: flex;
    gap: 6px;
    padding: 4px 16px 0;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .tabs button {
    border: 0;
    background: transparent;
    padding: 10px 14px;
    color: var(--mute);
    border-bottom: 2px solid transparent;
    font-weight: 500;
  }
  .tabs .cur {
    color: var(--ink);
    border-color: var(--acc);
  }
  .tabs small {
    color: var(--mute);
    font-size: 13px;
    margin-left: 6px;
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }
  .inner {
    position: relative;
    width: 100%;
  }
  .empty {
    color: var(--mute);
    padding: 24px 20px;
    margin: 0;
  }
  .row {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 44px;
    display: grid;
    grid-template-columns: 190px minmax(0, 1fr) auto;
    gap: 16px;
    align-items: center;
    padding: 0 20px 0 28px;
    border-bottom: 1px solid var(--line);
  }
  .row:hover {
    background: var(--hover);
  }
  .row.sel {
    background: var(--sel);
  }
  .row > * {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .f {
    color: var(--ink2);
  }
  .n {
    color: var(--mute);
    font-size: 13px;
    margin-left: 6px;
    font-weight: 400;
  }
  .s {
    color: var(--mute);
  }
  .s b {
    color: var(--ink2);
    font-weight: 500;
  }
  .d {
    text-align: right;
    color: var(--mute);
    font-size: 13px;
    min-width: 64px;
  }
  .acts {
    display: none;
    justify-content: flex-end;
    gap: 2px;
    overflow: visible;
  }
  .row:hover .acts {
    display: flex;
  }
  .row:hover .d {
    display: none;
  }
  .ic {
    width: 28px;
    height: 28px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink2);
  }
  .ic:hover {
    background: var(--field);
    color: var(--ink);
  }
  .ic svg {
    width: 17px;
    height: 17px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .u .f,
  .u .s b {
    color: var(--ink);
    font-weight: 650;
  }
  .u .d {
    color: var(--ink);
    font-weight: 600;
  }
  .dot {
    position: absolute;
    left: 13px;
    top: 50%;
    width: 7px;
    height: 7px;
    margin-top: -3.5px;
    border-radius: 50%;
    background: var(--acc);
  }
  .clip {
    width: 14px;
    height: 14px;
    margin-right: 8px;
    vertical-align: -2px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
  }
</style>
