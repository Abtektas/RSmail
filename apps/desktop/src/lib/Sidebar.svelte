<script lang="ts">
  import type { Account, AccountNo, Counts, Health, Page, View } from './api';
  import { linux } from './platform';
  import { strings } from './strings';
  import { healthStatus } from './healthStatus';
  import { STAR } from './actionIcons';

  let {
    view,
    counts,
    health,
    onselect,
    page = 'list',
    draftCount = 0,
    oncompose = () => {},
    ondrafts = () => {},
    ondiagnostics = () => {},
    onsettings = () => {},
    accounts = [],
    account = null,
    onaccount = () => {},
    onadd = () => {},
  }: {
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
    onsettings?: () => void;
    /** Those that are open; shown when there is more than one. */
    accounts?: Account[];
    /** The one whose mail the window shows. */
    account?: AccountNo | null;
    onaccount?: (account: AccountNo) => void;
    onadd?: () => void;
  } = $props();

  const inInbox = $derived(view === 'primary' || view === 'promotions');

  const ICONS = {
    compose: ['M12 20h9', 'M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z'],
    inbox: ['M3 13h5l2 3h4l2-3h5', 'M5 5h14l2 8v6H3v-6Z'],
    starred: [STAR],
    drafts: ['M14 3H6v18h12V7Z', 'M14 3v4h4', 'M9 13h6', 'M9 17h4'],
    sent: ['M21 3 10 14', 'm21 3-7 18-4-7-7-4Z'],
    all: ['M3 6h18v12H3Z', 'm3 7 9 7 9-7'],
    spam: ['M12 3 2 20h20Z', 'M12 10v4', 'M12 17v.01'],
    trash: ['M4 7h16', 'M9 7V4h6v3', 'm6 7 1 13h10l1-13'],
    settings: ['M4 7h9', 'M17 7h3', 'M4 17h3', 'M11 17h9', 'M15 5v4', 'M9 15v4'],
  };

  const status = $derived(health ? healthStatus(health, Date.now() / 1000) : '');
</script>

{#snippet item(icon: keyof typeof ICONS, label: string, current: boolean, go: () => void, count = 0)}
  <button class="item" aria-current={current ? 'page' : undefined} aria-label={count ? `${label}, ${count}` : label} title={label} onclick={go}>
    <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each ICONS[icon] as d}<path {d} />{/each}</svg>
    <span class="label">{label}</span>
    {#if count}<small class="tabular">{count}</small><small class="tabular short" aria-hidden="true">{count > 99 ? '99+' : count}</small>{/if}
  </button>
{/snippet}

<nav class:linux data-tauri-drag-region>
  {#if accounts.length > 1}
    <div class="accounts" role="group" aria-label={strings.accounts.title}>
      {#each accounts as a (a.number)}
        <button class="item" aria-pressed={a.number === account} aria-label={strings.accounts.show(a.email)} title={a.email} onclick={() => onaccount(a.number)}>
          <span class="letter" aria-hidden="true">{a.email[0]?.toUpperCase()}</span>
          <span class="label">{a.email}</span>
        </button>
      {/each}
      <button class="item add" aria-label={strings.accounts.add} title={strings.accounts.add} onclick={onadd}>
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14" /><path d="M5 12h14" /></svg>
        <span class="label">{strings.accounts.add}</span>
      </button>
    </div>
  {/if}
  <button class="compose" aria-label={strings.newMail} title={strings.newMail} onclick={oncompose}>
    <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each ICONS.compose as d}<path {d} />{/each}</svg>
    <span class="label">{strings.newMail}</span>
  </button>
  {@render item('inbox', strings.views.inbox, page === 'list' && inInbox, () => onselect('primary'), counts?.primary)}
  {@render item('starred', strings.views.starred, page === 'list' && view === 'starred', () => onselect('starred'))}
  {@render item('drafts', strings.drafts, page === 'drafts', ondrafts, draftCount)}
  {@render item('sent', strings.views.sent, page === 'list' && view === 'sent', () => onselect('sent'))}
  {@render item('all', strings.views.all, page === 'list' && view === 'all', () => onselect('all'))}
  {@render item('spam', strings.views.spam, page === 'list' && view === 'spam', () => onselect('spam'), counts?.spam)}
  {@render item('trash', strings.views.trash, page === 'list' && view === 'trash', () => onselect('trash'))}
  <div class="rest" data-tauri-drag-region></div>
  {@render item('settings', strings.settings, page === 'settings', onsettings)}
  <button
    class="item health"
    class:off={!!health && !health.connected}
    class:warn={!!health?.warning || !!health?.problem}
    aria-current={page === 'diagnostics' ? 'page' : undefined}
    title={status ? `${strings.diagnostics}: ${status}` : strings.diagnostics}
    onclick={ondiagnostics}
  >
    <span class="dot" aria-hidden="true"></span><span class="label">{status || strings.diagnostics}</span>
  </button>
</nav>

<style>
  nav {
    width: 208px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 52px 12px 12px; /* room for the window buttons */
    background: var(--side);
    border-right: 1px solid var(--line);
    overflow: hidden auto;
  }
  /* The window has a title bar of its own. */
  nav.linux {
    padding-top: 12px;
  }
  .accounts {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-bottom: 12px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--line);
  }
  .letter {
    flex: none;
    width: 20px;
    height: 20px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--line);
    font-size: 11px;
    font-weight: 600;
  }
  .item[aria-pressed='true'] .letter {
    background: var(--acc);
    color: var(--onacc);
  }
  .add {
    color: var(--ink2);
  }
  button {
    flex: none;
    display: flex;
    align-items: center;
    border: 0;
    border-radius: 8px;
    background: transparent;
    text-align: left;
  }
  .compose {
    justify-content: center;
    gap: 8px;
    height: 40px;
    margin-bottom: 14px;
    border-radius: 10px;
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  .compose:focus-visible {
    outline-offset: 2px;
  }
  .item {
    position: relative;
    gap: 11px;
    height: 36px;
    padding: 0 12px;
    color: var(--ink);
  }
  .item:hover {
    background: var(--field);
  }
  .item[aria-current='page'],
  .item[aria-pressed='true'] {
    background: var(--sel);
    font-weight: 600;
  }
  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .compose .label {
    flex: none;
  }
  small {
    font-size: 12px;
    font-weight: 450;
    color: var(--mute);
  }
  .short {
    display: none;
  }
  .item[aria-current='page'] small {
    color: var(--ink2);
  }
  .rest {
    flex: 1;
  }
  .health {
    font-size: 12px;
    color: var(--mute);
  }
  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    margin: 0 5px;
    border-radius: 50%;
    background: var(--acc);
  }
  .health.off .dot {
    background: var(--mute);
  }
  .health.warn {
    color: var(--warn);
  }
  .health.warn .dot {
    background: var(--warn);
  }

  /* A narrow window keeps the icons only, so the mail gets the room. */
  @media (max-width: 1159px) {
    nav {
      width: 78px;
      padding-inline: 13px;
    }
    .item {
      justify-content: center;
      padding: 0;
    }
    .label {
      display: none;
    }
    .item small {
      display: none;
    }
    .item .short {
      display: block;
      position: absolute;
      top: 2px;
      right: 3px;
      font-size: 10px;
      font-weight: 600;
    }
    .rest {
      min-height: 0;
    }
  }
</style>
