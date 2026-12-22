<script lang="ts">
  import type { Counts, Health, View } from './api';
  import { strings } from './strings';
  import { healthStatus } from './healthStatus';

  let {
    email,
    view,
    counts,
    health,
    onselect,
    drafts = false,
    draftCount = 0,
    oncompose = () => {},
    ondrafts = () => {},
  }: {
    email: string;
    view: View;
    counts: Counts | null;
    health: Health | null;
    onselect: (v: View) => void;
    /** The Drafts list is showing (instead of `view`). */
    drafts?: boolean;
    draftCount?: number;
    oncompose?: () => void;
    ondrafts?: () => void;
  } = $props();

  const inInbox = $derived(!drafts && (view === 'primary' || view === 'promotions'));

  const status = $derived(health ? healthStatus(health, Date.now() / 1000) : '');
</script>

<nav>
  <div class="acct" title={email}>{email}</div>
  <button class="compose" onclick={oncompose}>{strings.newMail}</button>
  <button class:cur={inInbox} onclick={() => onselect('primary')}>
    {strings.views.inbox}
    {#if counts?.primary}<small class="tabular">{counts.primary}</small>{/if}
  </button>
  <button class:cur={drafts} onclick={ondrafts}>
    {strings.drafts}
    {#if draftCount}<small class="tabular">{draftCount}</small>{/if}
  </button>
  <button class:cur={!drafts && view === 'sent'} onclick={() => onselect('sent')}>{strings.views.sent}</button>
  <button class:cur={!drafts && view === 'all'} onclick={() => onselect('all')}>{strings.views.all}</button>
  <hr />
  <button class:cur={!drafts && view === 'spam'} onclick={() => onselect('spam')}>
    {strings.views.spam}
    {#if counts?.spam}<small class="tabular">{counts.spam}</small>{/if}
  </button>
  <button class:cur={!drafts && view === 'trash'} onclick={() => onselect('trash')}>{strings.views.trash}</button>
  <div class="health" class:warn={!!health?.warning}>{status}</div>
</nav>

<style>
  .compose {
    margin: 0 0 10px;
    justify-content: center;
    background: var(--accbg);
    color: var(--accink);
    font-weight: 600;
  }
  nav {
    grid-area: side;
    display: flex;
    flex-direction: column;
    background: var(--side);
    padding: 14px 10px;
    border-right: 1px solid var(--line);
    overflow: hidden;
  }
  .acct {
    font-size: 13px;
    color: var(--mute);
    padding: 2px 12px 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  button {
    display: flex;
    justify-content: space-between;
    align-items: center;
    width: 100%;
    padding: 7px 12px;
    margin-bottom: 1px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
    text-align: left;
  }
  button:hover {
    background: var(--hover);
  }
  button.cur {
    background: var(--accbg);
    color: var(--accink);
    font-weight: 600;
  }
  small {
    font-size: 13px;
    opacity: 0.75;
  }
  hr {
    border: 0;
    border-top: 1px solid var(--line);
    margin: 10px 6px;
    width: calc(100% - 12px);
  }
  .health {
    margin-top: auto;
    padding: 8px 12px 0;
    font-size: 12px;
    color: var(--mute);
  }
  .health.warn {
    color: var(--warn);
  }
</style>
