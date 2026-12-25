<script lang="ts">
  import { typingIn } from './lib/keys';
  import { onMount } from 'svelte';
  import { loadAppearance } from './lib/appearance';
  import { custom, keySigns, loadCustom } from './lib/custom';
  import CommandHost, { runCommand } from './lib/CommandHost.svelte';
  import Palette, { type PaletteItem } from './lib/Palette.svelte';
  import {
    api,
    onEvent,
    scopeOf,
    showAccount,
    shownAccount,
    type Account,
    type Counts,
    type Health,
    type Page,
    type SyncBusy,
    type SyncStatus,
    type View,
  } from './lib/api';
  import { strings } from './lib/strings';
  import Banner from './lib/Banner.svelte';
  import Sidebar from './lib/Sidebar.svelte';
  import SignIn from './lib/SignIn.svelte';
  import SignInForm from './lib/SignInForm.svelte';
  import ThreadList from './lib/ThreadList.svelte';
  import ThreadView from './lib/ThreadView.svelte';
  import SearchView from './lib/SearchView.svelte';
  import SearchField from './lib/SearchField.svelte';
  import Settings from './lib/settings/Settings.svelte';
  import Toast from './lib/Toast.svelte';
  import ConfirmDialog from './lib/ConfirmDialog.svelte';
  import ComposeHost from './lib/ComposeHost.svelte';
  import DraftsView from './lib/DraftsView.svelte';
  import Diagnostics from './lib/Diagnostics.svelte';
  import { composer, openComposer, saveAll } from './lib/composeStore';
  import { emptyDraft } from './lib/compose';
  import { showToast } from './lib/toast';

  let email = $state<string | null | undefined>(undefined);

  function signedIn(account: Account | null) {
    if (account) showAccount(account.number);
    email = account?.email ?? null;
    refresh();
  }

  let view = $state<View>('primary');
  let counts = $state<Counts | null>(null);
  let health = $state<Health | null>(null);
  const problem = $derived(health?.problem);
  let syncBusy = $state(false);
  let query = $state('');
  let changed = $state(0);
  /** The thread shown over the list or the search results. */
  let open = $state<{ thrid: string } | null>(null);
  /** The submitted search; `null` shows the list. */
  let search = $state<string | null>(null);
  let width = $state(window.innerWidth);
  /** Room for a mail beside the list; otherwise it covers the list. */
  const split = $derived(width >= 860);
  /** Drafts replace the thread list; Diagnostics and Settings use the reading pane. */
  let page = $state<Page>('list');
  let draftCount = $state(0);

  async function countDrafts() {
    draftCount = (await api.listDrafts().catch(() => [])).length;
  }

  function clearSearch() {
    search = null;
    query = '';
    open = null;
  }

  function show(p: Page) {
    page = p;
    peek = false;
    clearSearch();
  }

  /** Diagnostics or Settings show where a mail would. */
  const side = $derived(page === 'diagnostics' || page === 'settings');
  /** Narrow window: the search field was asked for while a mail lies over it. The mail stays, out of sight. */
  let peek = $state(false);
  const covered = $derived(!split && (open !== null || side) && !peek);
  let replying = $state(false);
  /** The arrow keys must not take the user away from a page or a reply they are at. */
  const listKeys = $derived(peek || (!side && !replying));

  $effect(() => {
    open;
    page;
    split;
    peek = false;
  });

  function openThread(t: { thrid: string }) {
    if (side) page = 'list';
    peek = false;
    if (t.thrid !== open?.thrid) open = t;
    // It may have been marked unread since.
    else api.markRead(t.thrid).catch(() => {});
  }

  let reader = $state<ReturnType<typeof ThreadView>>();
  /** The list of commands, as it was when it opened. */
  let palette = $state<PaletteItem[] | null>(null);

  function openPalette() {
    const commands = strings.commands;
    const go = (id: string, title: string, run: () => void) => ({ id: `go-${id}`, title, hint: commands.goTo, run });
    const folder = (v: View) =>
      go(v, strings.views[v], () => {
        view = v;
        show('list');
      });
    const msgid = reader?.current();
    const own = msgid ? $custom.commands : [];
    palette = [
      ...(reader?.commands() ?? []),
      ...own.map((c) => ({
        id: `own-${c.id}`,
        title: c.title,
        hint: c.key ? `${commands.own} ${keySigns(c.key)}` : commands.own,
        run: () => void runCommand(c, msgid!),
      })),
      { id: 'new', title: strings.newMail, run: () => openComposer(emptyDraft()) },
      { id: 'sync', title: strings.diag.syncNow, run: () => void api.syncNow().catch(() => show('diagnostics')) },
      ...(['primary', 'promotions', 'starred'] as const).map(folder),
      go('drafts', strings.drafts, () => show('drafts')),
      ...(['sent', 'all', 'spam', 'trash'] as const).map(folder),
      go('settings', strings.settings, () => show('settings')),
      go('diagnostics', strings.diagnostics, () => show('diagnostics')),
    ];
  }

  /** The menu bar asks: for the list, or for one of the user's own commands. */
  function menuCommand(id: string | null) {
    if (!email || document.querySelector('dialog[open], [aria-modal="true"]')) return;
    if (id === null) return openPalette();
    const own = $custom.commands.find((c) => c.id === id);
    const msgid = reader?.current();
    if (own && msgid) void runCommand(own, msgid);
    else if (own) showToast(strings.commands.noMail, null);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.metaKey && e.key === ',') {
      e.preventDefault();
      return show('settings');
    }
    if (e.key !== 'Escape' || e.defaultPrevented || open || search === null) return;
    if (typingIn(e.target)) return;
    clearSearch();
  }

  async function refresh() {
    if (!email) return;
    [counts, health] = await Promise.all([api.unreadCounts(), api.health()]);
    void countDrafts();
    syncBusy = health.syncBusy;
  }

  /** Goes where a clicked notification or the tray menu leads. An open composer stays. */
  async function followTarget() {
    if (!email) return;
    const target = await api.takeTarget().catch(() => null);
    if (!target) return;
    // Its entries are for the mail that was open.
    palette = null;
    if (target.kind === 'diagnostics') return show('diagnostics');
    show('list');
    view = 'primary';
    if (target.kind === 'thread') open = { thrid: target.thrid };
  }

  $effect(() => {
    api.threadOpen(open?.thrid ?? null).catch(() => {});
  });

  onMount(() => {
    void loadAppearance();
    void loadCustom();
    const offs = [
      onEvent<SyncBusy>('sync-busy', (p) => {
        if (p.account === shownAccount()) syncBusy = p.busy;
      }),
      onEvent<SyncStatus>('sync-status', (h) => {
        if (h.account === shownAccount()) health = h;
      }),
      onEvent('threads-changed', () => {
        changed++;
        refresh();
      }),
      onEvent('new-mail', refresh),
      onEvent('open-target', followTarget),
      onEvent('menu-command', menuCommand),
      onEvent('save-now', () => void saveAll().then(api.quitReady)),
      onEvent('outbox-changed', countDrafts),
      onEvent('drafts-changed', countDrafts),
      onEvent('send-failed', countDrafts),
      onEvent('sent', () => {
        showToast(strings.sent, null);
        countDrafts();
      }),
    ];
    const unsubComposer = composer.subscribe(() => void countDrafts());
    // Listen first: what happens before is in `health`, the rest is an event.
    Promise.allSettled(offs)
      .then(() => api.account())
      .then((a) => {
        signedIn(a);
        // The click may have launched the app.
        followTarget();
      });
    const tick = setInterval(() => (health = health && { ...health }), 30_000);
    return () => {
      clearInterval(tick);
      unsubComposer();
      offs.forEach((p) => p.then((off) => off()));
    };
  });

  /** Signing in again happens over the window: what is open stays. */
  let renewing = $state(false);

  function modal(node: HTMLDialogElement) {
    node.showModal();
  }

  // While the dialog is open, no view behind it sees a key.
  $effect(() => {
    if (!renewing) return;
    const stop = (e: KeyboardEvent) => e.stopPropagation();
    window.addEventListener('keydown', stop, true);
    return () => window.removeEventListener('keydown', stop, true);
  });
</script>

{#snippet top()}
  <div class="top" data-tauri-drag-region>
    {#if !split}
      <button onclick={() => (page = 'list')} title={strings.back} aria-label={strings.back}>
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M15 18l-6-6 6-6" /></svg>
      </button>
    {/if}
  </div>
{/snippet}

<!-- The user may come back from editing the files. -->
<svelte:window {onkeydown} onfocus={loadCustom} bind:innerWidth={width} />

{#if email === null}
  <SignIn
    onsignedin={(a) => {
      signedIn(a);
      // Diagnostics may have been asked for in the tray meanwhile.
      followTarget();
    }}
  />
{:else if email}
  <div class="app">
    <Sidebar
      {view}
      {counts}
      {health}
      {page}
      {draftCount}
      oncompose={() => openComposer(emptyDraft())}
      ondrafts={() => show('drafts')}
      ondiagnostics={() => show('diagnostics')}
      onsettings={() => show('settings')}
      onselect={(v) => {
        view = v;
        show('list');
      }}
    />
    <main>
      {#if problem?.kind === 'signed_out'}
        <Banner>{strings.signedOut}<button onclick={() => (renewing = true)}>{strings.signInAgain}</button></Banner>
      {:else if problem?.kind === 'keychain'}
        <Banner>{strings.keychainFailed(problem.detail)}</Banner>
      {/if}
      {#if syncBusy}
        <Banner>{strings.syncBusy}</Banner>
      {/if}
      <Banner failures />
      <div class="panes" class:split>
        <section class="column" class:covered>
          <SearchField
            bind:value={query}
            onsubmit={(q) => {
              page = 'list';
              search = q;
              open = null;
            }}
            onescape={() => {
              if (peek) peek = false;
              else if (search !== null) clearSearch();
            }}
            onsummon={() => (peek = covered || peek)}
          />
          <div class="stage">
            {#if page === 'drafts'}
              <DraftsView />
            {:else}
              <ThreadList
                {view}
                {counts}
                {changed}
                active={search === null && !covered}
                keys={listKeys}
                follow={split}
                openId={open?.thrid ?? null}
                onview={(v) => {
                  view = v;
                  if (split) open = null;
                }}
                onopen={openThread}
                onclosed={() => (open = null)}
              />
            {/if}
            {#if search !== null}
              <SearchView
                query={search}
                active={!covered}
                keys={listKeys}
                follow={split}
                openId={open?.thrid ?? null}
                onopen={openThread}
              />
            {/if}
          </div>
        </section>
        {#if split || open || side}
          <section class="reading" class:covered={!split && peek}>
            {#if page === 'diagnostics'}
              {@render top()}
              <div class="sheet"><Diagnostics /></div>
            {:else if page === 'settings'}
              {@render top()}
              <div class="sheet"><Settings {email} /></div>
            {:else if open}
              <ThreadView
                bind:this={reader}
                oncommands={openPalette}
                thrid={open.thrid}
                {changed}
                back={!split}
                scope={search === null ? scopeOf(view) : undefined}
                onreply={(on) => (replying = on)}
                onclose={() => (peek ? (peek = false) : (open = null))}
              />
            {:else}
              {@render top()}
              <p class="nothing">{strings.nothingOpen}</p>
            {/if}
          </section>
        {/if}
      </div>
    </main>
  </div>
{/if}

{#if renewing && email}
  <dialog
    class="renew"
    aria-labelledby="renew-title"
    use:modal
    onclose={() => (renewing = false)}
  >
    <h2 id="renew-title">{strings.signInAgain}</h2>
    <SignInForm
      {email}
      onsignedin={(a) => {
        renewing = false;
        signedIn(a);
      }}
    />
    <button class="cancel" onclick={(e) => e.currentTarget.closest('dialog')?.close()}>{strings.cancel}</button>
  </dialog>
{/if}

{#if palette}
  <Palette items={palette} onclose={() => (palette = null)} />
{/if}

<CommandHost />
<Toast />
<ComposeHost />
<ConfirmDialog />

<style>
  .renew {
    margin: auto;
    padding: 18px 20px;
    background: var(--bg);
    color: var(--ink);
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  .renew::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  .renew h2 {
    margin: 0 0 10px;
    font-size: 16px;
  }
  .cancel {
    width: 100%;
    margin-top: 8px;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 8px 18px;
    background: var(--bg);
  }
  .app {
    height: 100vh;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
  }
  main {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .panes {
    position: relative;
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-height: 0;
  }
  .panes.split {
    grid-template-columns: clamp(300px, 27vw, var(--list-width)) minmax(0, 1fr);
  }
  .column {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--list);
  }
  .split .column {
    border-right: 1px solid var(--line);
  }
  .covered {
    visibility: hidden;
  }
  .stage {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .reading {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg);
  }
  .panes:not(.split) .reading {
    position: absolute;
    inset: 0;
  }
  .reading > :global(article) {
    flex: 1;
    min-height: 0;
  }
  .top {
    flex: none;
    min-height: 28px;
  }
  .top button {
    width: 38px;
    height: 34px;
    margin: 9px 0 0 16px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
  }
  .top button:hover {
    background: var(--hover);
  }
  .sheet {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }
  .nothing {
    flex: 1;
    display: grid;
    place-items: center;
    margin: 0 0 60px;
    color: var(--mute);
  }
</style>
