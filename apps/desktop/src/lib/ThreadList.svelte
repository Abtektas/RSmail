<script lang="ts">
  import { focusSelected, inOverlay, onOwnButton, typingIn } from './keys';
  import { onDestroy, untrack } from 'svelte';
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { api, scopeOf, type ActionName, type Counts, type Id, type Thread, type View } from './api';
  import { menuActions, performReporting, rowActions } from './actions';
  import { ACTION_ICONS } from './actionIcons';
  import { appearance } from './appearance';
  import Avatar from './Avatar.svelte';
  import { groupByDay } from './dayGroups';
  import { formatRowDate, senderName } from './format';
  import Icon from './Icon.svelte';
  import RowMenu from './RowMenu.svelte';
  import { soon } from './soon';
  import { isInboxView, isNavKey, nextAfterRemoval, nextIndex, removesRow, reselect } from './listNav';
  import { strings } from './strings';
  import { today } from './today';

  const PAGE = 100;
  const HEADING = 34;
  const ROW = { comfortable: 78, compact: 50 };

  let {
    view,
    counts,
    changed,
    active,
    keys = true,
    follow = false,
    openId = null,
    onview,
    onopen,
    onclosed = () => {},
  }: {
    view: View;
    counts: Counts | null;
    /** Bumped on `threads-changed`. */
    changed: number;
    /** False while something covers the list. */
    active: boolean;
    /** False while the arrow keys belong to what is beside the list. */
    keys?: boolean;
    /** The reading pane is beside the list: moving with the keys opens the mail. */
    follow?: boolean;
    /** The thread in the reading pane. */
    openId?: Id | null;
    onview: (v: View) => void;
    onopen: (t: Thread) => void;
    /** An action on its row took the open thread out of the list. */
    onclosed?: () => void;
  } = $props();

  let rows = $state.raw<Thread[]>([]);
  let done = $state(false);
  let loading = false;
  let selected = $state(-1);
  let scroller = $state<HTMLDivElement | null>(null);
  const now = $derived(new Date($today));
  let generation = 0;

  const inbox = $derived(isInboxView(view));
  let unreadOnly = $state(false);
  const filtered = $derived(inbox && unreadOnly);
  /** Read while the filter is on: they stay until it is off. */
  const kept = new Set<Id>();

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scroller,
    estimateSize: () => ROW.comfortable,
    overscan: 12,
  });

  const groups = $derived(
    groupByDay(
      rows.map((t) => t.lastDate),
      now,
    ),
  );
  const compact = $derived($appearance.density === 'compact');

  $effect(() => {
    const { items } = groups;
    const row = ROW[$appearance.density];
    const el = scroller;
    untrack(() => {
      $virtualizer.setOptions({
        count: items.length,
        getScrollElement: () => el,
        estimateSize: (i) => (items[i]?.kind === 'day' ? HEADING : row),
      });
      // Sizes are kept by place, and a heading may now be where a mail was.
      $virtualizer.measure();
    });
  });

  // Also a thread opened by a notification gets its row marked: once, or a
  // page coming in would pull the selection back while the keys move it.
  let marked: Id | null = null;
  $effect(() => {
    if (openId === marked) return;
    const at = openId ? rows.findIndex((t) => t.thrid === openId) : -1;
    if (openId && at < 0) return; // not loaded yet
    marked = openId;
    if (at >= 0) selected = at;
  });

  const opening = soon();
  onDestroy(opening.cancel);
  // What the reading pane shows now was chosen later than the pending mail.
  $effect(() => {
    openId;
    keys;
    opening.cancel();
  });

  function openRow(t: Thread) {
    opening.cancel();
    onopen(t);
  }

  /** A row stays the same element when mail above it comes or goes. */
  function keyAt(place: number): string {
    const item = groups.items[place];
    return (item?.kind === 'mail' && rows[item.index]?.thrid) || `place-${place}`;
  }

  /** The last mail at or above a place in the list. */
  function mailAt(place: number): number {
    for (let i = place; i >= 0; i--) {
      const item = groups.items[i];
      if (item?.kind === 'mail') return item.index;
    }
    return 0;
  }

  function fetchRows(after: Thread | undefined, n: number): Promise<Thread[]> {
    const cursor = after ? { lastDate: after.lastDate, thrid: after.thrid } : null;
    return api.listThreads(view, cursor, n, filtered ? [...kept] : null);
  }

  // Opening a mail marks it as read.
  $effect(() => {
    if (openId && filtered && rows.some((t) => t.thrid === openId)) kept.add(openId);
  });

  async function loadMore() {
    if (loading || done) return;
    loading = true;
    const gen = generation;
    try {
      const page = await fetchRows(rows.at(-1), PAGE);
      if (gen !== generation) return;
      rows = rows.concat(page);
      done = page.length < PAGE;
    } finally {
      loading = false;
    }
  }

  // A new view starts from the top. The filter ends with the Inbox.
  $effect(() => {
    view;
    filtered;
    untrack(() => {
      if (!inbox) unreadOnly = false;
      kept.clear();
      generation++;
      opening.cancel();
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
    const lastVisible = mailAt(items.at(-1)?.index ?? 0);
    const n = Math.max(PAGE, Math.min(rows.length, lastVisible + 50));
    const keep = rows[selected]?.thrid;
    const gen = ++generation;
    fetchRows(undefined, n).then((fresh) => {
      if (gen !== generation) return;
      rows = fresh;
      done = fresh.length < n;
      selected = reselect(fresh, keep, selected);
    });
  }

  // Page in when the visible range nears the end.
  $effect(() => {
    const last = $virtualizer.getVirtualItems().at(-1);
    const n = groups.items.length;
    if (last && last.index >= n - 20) untrack(loadMore);
  });

  function onkeydown(e: KeyboardEvent) {
    if (!active || !keys || e.metaKey || e.ctrlKey || e.altKey) return;
    if (typingIn(e.target) || inOverlay(e.target)) return;
    if (isNavKey(e.key)) {
      e.preventDefault();
      const before = selected;
      selected = nextIndex(selected, e.key, rows.length);
      if (selected < 0) return;
      // The first mail brings its heading along.
      if (selected === 0) $virtualizer.scrollToOffset(0);
      else $virtualizer.scrollToIndex(groups.at[selected], { align: 'auto' });
      void focusSelected(scroller);
      const t = rows[selected];
      if (follow && selected !== before) opening.run(() => onopen(t));
    } else if (e.key === 'Enter' && rows[selected] && !onOwnButton(e.target)) {
      e.preventDefault();
      openRow(rows[selected]);
    }
  }

  const scope = $derived(scopeOf(view));

  let menu = $state<{ x: number; y: number; thread: Thread } | null>(null);

  async function act(t: Thread, action: ActionName) {
    menu = null;
    if (action === 'mark_read' && filtered) kept.add(t.thrid);
    const ok = await performReporting(t.thrid, scope, action, t.subject || strings.noSubject);
    if (!ok) return;
    if (t.thrid === openId && (action === 'delete_forever' || removesRow(view, action))) onclosed();
    if (action === 'mark_read' || action === 'mark_unread') {
      rows = rows.map((r) => (r.thrid === t.thrid ? { ...r, unread: action === 'mark_unread' } : r));
    } else if (action === 'star' || (action === 'unstar' && !removesRow(view, action))) {
      rows = rows.map((r) => (r.thrid === t.thrid ? { ...r, starred: action === 'star' } : r));
    } else if (removesRow(view, action)) {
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
</script>

<svelte:window {onkeydown} />

<div class="list" class:hidden={!active}>
  <div class="head" data-tauri-drag-region>
    <h1>{filtered ? strings.unread : inbox ? strings.views.inbox : strings.views[view]}</h1>
    {#if inbox}
      <div class="tabs" role="tablist">
        <button role="tab" aria-selected={view === 'primary'} onclick={() => onview('primary')}>
          {strings.views.primary}
        </button>
        <button role="tab" aria-selected={view === 'promotions'} onclick={() => onview('promotions')}>
          {strings.views.promotions}
          {#if counts?.promotions}<small class="tabular">{counts.promotions}</small>{/if}
        </button>
      </div>
      <button class="ic filter" aria-pressed={unreadOnly} title={strings.onlyUnread} aria-label={strings.onlyUnread} onclick={() => (unreadOnly = !unreadOnly)}>
        <Icon name="filter" />
      </button>
    {/if}
  </div>
  <div class="scroll" bind:this={scroller}>
    {#if done && rows.length === 0}
      <p class="empty">{filtered ? strings.noUnread : strings.emptyView}</p>
    {/if}
    <div class="inner" style:height="{$virtualizer.getTotalSize()}px">
      {#each $virtualizer.getVirtualItems() as place (keyAt(place.index))}
        {@const item = groups.items[place.index]}
        {#if item?.kind === 'day'}
          <h2 style:transform="translateY({place.start}px)" style:height="{HEADING}px">{item.label}</h2>
        {:else if item && rows[item.index]}
          {@const t = rows[item.index]}
          {@const current = item.index === selected}
          <div
            class="row"
            class:u={t.unread}
            class:sel={current}
            class:compact
            style:transform="translateY({place.start}px)"
            style:height="{place.size}px"
          >
            <button
              class="open"
              tabindex={current || (selected < 0 && item.index === 0) ? 0 : -1}
              aria-current={current ? 'true' : undefined}
              onclick={() => {
                selected = item.index;
                openRow(t);
              }}
              oncontextmenu={(e) => oncontextmenu(e, t)}
            >
              {#if !compact}<Avatar sender={t.participants[0]} />{/if}
              <span class="text">
                <span class="line">
                  <span class="f">{t.participants.map(senderName).join(', ')}</span>
                  {#if t.messageCount > 1}<span class="n tabular">{t.messageCount}</span>{/if}
                  <span class="gap"></span>
                  {#if t.hasAttachments}<svg class="clip" viewBox="0 0 24 24" role="img" aria-label={strings.hasAttachment}
                      ><path d="m21 11-8.6 8.6a5 5 0 0 1-7-7L14 4a3.3 3.3 0 0 1 4.7 4.7L10 17.3a1.7 1.7 0 0 1-2.3-2.3l8-8" /></svg
                    >{/if}
                  <span class="d tabular">{formatRowDate(t.lastDate, now)}</span>
                </span>
                <span class="line">
                  <span class="s">{t.subject || strings.noSubject}</span>
                  {#if t.starred}<span class="starred" role="img" aria-label={strings.starred}><Icon name="star" /></span>{/if}
                  {#if t.unread}<span class="dot" role="img" aria-label={strings.unread}></span>{/if}
                </span>
                {#if !compact}<span class="snip">{t.snippet ?? ''}</span>{/if}
              </span>
            </button>
            <div class="acts">
              {#each rowActions(scope, t.unread, t.starred) as a (a)}
                <button class="ic" class:starred={a === 'unstar'} title={strings.actionTips[a]} aria-label={strings.actionTips[a]} onclick={() => act(t, a)}>
                  <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each ACTION_ICONS[a] as d}<path {d} />{/each}</svg>
                </button>
              {/each}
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
    actions={menuActions(scope, m.thread.unread, m.thread.starred)}
    onpick={(a) => act(m.thread, a)}
    onclose={() => (menu = null)}
  />
{/if}

<style>
  .list {
    flex: 1;
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .hidden {
    visibility: hidden; /* keeps the scroll position under what covers it */
  }
  .head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 46px;
    padding: 0 14px 0 20px;
  }
  h1 {
    flex: 1;
    margin: 0;
    font-size: 21px;
    font-weight: 700;
    letter-spacing: -0.01em;
    white-space: nowrap;
  }
  .tabs {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: 9px;
    background: var(--field);
    font-size: 12.5px;
  }
  .tabs button {
    height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--ink2);
    white-space: nowrap;
  }
  .tabs button[aria-selected='true'] {
    background: var(--bg);
    color: var(--ink);
    font-weight: 600;
  }
  .tabs small {
    margin-left: 3px;
    font-size: 11.5px;
    color: var(--mute);
  }
  /* The heading needs the room of the count. */
  @container (max-width: 355px) {
    h1 {
      font-size: 18px;
    }
    .tabs button {
      padding: 0 8px;
    }
    .tabs small {
      display: none;
    }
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
    margin: 0;
    padding: 16px 20px;
    color: var(--mute);
  }
  h2 {
    position: absolute;
    top: 0;
    left: 0;
    margin: 0;
    padding: 12px 20px 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--mute);
  }
  .row {
    position: absolute;
    top: 0;
    left: 8px;
    width: calc(100% - 16px);
  }
  .open {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 12px;
    border: 0;
    border-radius: 10px;
    background: transparent;
    text-align: left;
  }
  .row:hover .open {
    background: var(--hover);
  }
  .row.sel .open {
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
    align-items: center;
    gap: 6px;
  }
  .f,
  .s,
  .snip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .gap {
    flex: 1;
  }
  .n,
  .d {
    flex: none;
    font-size: 12px;
    color: var(--mute);
  }
  .s {
    flex: 1;
    font-size: 13.5px;
    color: var(--ink2);
  }
  .snip {
    min-height: 1.45em;
    font-size: 13px;
    color: var(--mute);
  }
  .sel .snip,
  .sel .n,
  .sel .d {
    color: var(--ink2);
  }
  .u .f,
  .u .s {
    color: var(--ink);
    font-weight: 650;
  }
  .line .starred {
    flex: none;
    display: flex;
  }
  .line .starred :global(.icon) {
    width: 14px;
    height: 14px;
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--acc);
  }
  .clip {
    flex: none;
    width: 13px;
    height: 13px;
    color: var(--mute);
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
  }
  /* Over the date, for the mouse and for the keyboard. */
  .acts {
    position: absolute;
    top: 6px;
    right: 6px;
    display: none;
    gap: 2px;
    border-radius: 7px;
    background: var(--hover);
  }
  .sel .acts {
    background: var(--sel);
  }
  .row:hover .acts,
  .row:has(:focus-visible) .acts {
    display: flex;
  }
  .ic {
    width: 28px;
    height: 26px;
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
  .filter {
    flex: none;
  }
  .filter[aria-pressed='true'] {
    background: var(--accbg);
    color: var(--accink);
  }
  .ic.starred {
    color: var(--star);
  }
</style>
