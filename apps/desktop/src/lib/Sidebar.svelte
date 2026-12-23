<script lang="ts">
  import type { Counts, Health, Page, View } from './api';
  import { strings } from './strings';
  import { healthStatus } from './healthStatus';

  let {
    email,
    view,
    counts,
    health,
    onselect,
    page = 'list',
    draftCount = 0,
    oncompose = () => {},
    ondrafts = () => {},
    ondiagnostics = () => {},
  }: {
    email: string;
    view: View;
    counts: Counts | null;
    health: Health | null;
    onselect: (v: View) => void;
    /** What is showing; `view` counts only for `list`. */
    page?: Page;
    draftCount?: number;
    oncompose?: () => void;
    ondrafts?: () => void;
    ondiagnostics?: () => void;
  } = $props();

  const inInbox = $derived(page === 'list' && (view === 'primary' || view === 'promotions'));

  const status = $derived(health ? healthStatus(health, Date.now() / 1000) : '');
</script>

<nav>
  <div class="acct" title={email}>{email}</div>
  <button class="compose" onclick={oncompose}>{strings.newMail}</button>
  <button class:cur={inInbox} onclick={() => onselect('primary')}>
    {strings.views.inbox}
    {#if counts?.primary}<small class="tabular">{counts.primary}</small>{/if}
  </button>
  <button class:cur={page === 'drafts'} onclick={ondrafts}>
    {strings.drafts}
    {#if draftCount}<small class="tabular">{draftCount}</small>{/if}
  </button>
  <button class:cur={page === 'list' && view === 'sent'} onclick={() => onselect('sent')}>{strings.views.sent}</button>
  <button class:cur={page === 'list' && view === 'all'} onclick={() => onselect('all')}>{strings.views.all}</button>
  <hr />
  <button class:cur={page === 'list' && view === 'spam'} onclick={() => onselect('spam')}>
    {strings.views.spam}
    {#if counts?.spam}<small class="tabular">{counts.spam}</small>{/if}
  </button>
  <button class:cur={page === 'list' && view === 'trash'} onclick={() => onselect('trash')}>{strings.views.trash}</button>
  <button
    class="health"
    class:cur={page === 'diagnostics'}
    class:warn={!!health?.warning}
    title={strings.diagnostics}
    onclick={ondiagnostics}>{status || strings.diagnostics}</button
  >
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
    margin: auto 0 0;
    padding: 6px 12px;
    font-size: 12px;
    color: var(--mute);
  }
  .health.warn {
    color: var(--warn);
  }
</style>
