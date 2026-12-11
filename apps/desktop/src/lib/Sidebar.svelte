<script lang="ts">
  import type { Counts, Health, View } from './api';
  import { strings } from './strings';

  let {
    email,
    view,
    counts,
    health,
    onselect,
  }: { email: string; view: View; counts: Counts | null; health: Health | null; onselect: (v: View) => void } =
    $props();

  const inInbox = $derived(view === 'primary' || view === 'promotions');

  function ago(unix: number): string {
    const s = Math.max(0, Math.round(Date.now() / 1000 - unix));
    if (s < 60) return 'just now';
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    return `${Math.floor(s / 3600)} h ago`;
  }

  const status = $derived.by(() => {
    if (!health) return '';
    if (health.lastSuccessAt === null) return strings.initialSync;
    if (health.warning) return health.warning;
    if (!health.connected) return strings.offline;
    return strings.syncedAt(ago(health.lastSuccessAt));
  });
</script>

<nav>
  <div class="acct" title={email}>{email}</div>
  <button class:cur={inInbox} onclick={() => onselect('primary')}>
    {strings.views.inbox}
    {#if counts?.primary}<small class="tabular">{counts.primary}</small>{/if}
  </button>
  <button class:cur={view === 'sent'} onclick={() => onselect('sent')}>{strings.views.sent}</button>
  <button class:cur={view === 'all'} onclick={() => onselect('all')}>{strings.views.all}</button>
  <hr />
  <button class:cur={view === 'spam'} onclick={() => onselect('spam')}>
    {strings.views.spam}
    {#if counts?.spam}<small class="tabular">{counts.spam}</small>{/if}
  </button>
  <button class:cur={view === 'trash'} onclick={() => onselect('trash')}>{strings.views.trash}</button>
  <div class="health" class:warn={!!health?.warning}>{status}</div>
</nav>

<style>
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
