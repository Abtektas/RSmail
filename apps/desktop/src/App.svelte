<script lang="ts">
  import { typingIn } from './lib/keys';
  import { onMount } from 'svelte';
  import { api, onEvent, type Counts, scopeOf, type Health, type Page, type View } from './lib/api';
  import { strings } from './lib/strings';
  import Banner from './lib/Banner.svelte';
  import Sidebar from './lib/Sidebar.svelte';
  import SignIn from './lib/SignIn.svelte';
  import ThreadList from './lib/ThreadList.svelte';
  import ThreadView from './lib/ThreadView.svelte';
  import SearchView from './lib/SearchView.svelte';
  import TitleBar from './lib/TitleBar.svelte';
  import Toast from './lib/Toast.svelte';
  import ConfirmDialog from './lib/ConfirmDialog.svelte';
  import ComposeHost from './lib/ComposeHost.svelte';
  import DraftsView from './lib/DraftsView.svelte';
  import Diagnostics from './lib/Diagnostics.svelte';
  import { composer, openComposer } from './lib/composeStore';
  import { emptyDraft } from './lib/compose';
  import { showToast } from './lib/toast';

  let email = $state<string | null | undefined>(undefined);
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
  /** Drafts and Diagnostics replace the thread list. */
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
    clearSearch();
  }

  function onkeydown(e: KeyboardEvent) {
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
    if (target.kind === 'diagnostics') return show('diagnostics');
    show('list');
    view = 'primary';
    if (target.kind === 'thread') open = { thrid: target.thrid };
  }

  $effect(() => {
    api.threadOpen(open?.thrid ?? null).catch(() => {});
  });

  onMount(() => {
    const offs = [
      onEvent<{ busy: boolean }>('sync-busy', (p) => (syncBusy = p.busy)),
      onEvent<Health>('sync-status', (h) => (health = h)),
      onEvent('threads-changed', () => {
        changed++;
        refresh();
      }),
      onEvent('new-mail', refresh),
      onEvent('open-target', followTarget),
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
        email = a;
        refresh();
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

  async function signInAgain() {
    try {
      email = await api.signIn();
      refresh();
    } catch {
      // The banner stays; the user can try again.
    }
  }
</script>

<svelte:window {onkeydown} />

{#if email === null}
  <SignIn
    onsignedin={(e) => {
      email = e;
      refresh();
      // Diagnostics may have been asked for in the tray meanwhile.
      followTarget();
    }}
  />
{:else if email}
  <div class="app">
    <TitleBar
      bind:value={query}
      onsubmit={(q) => {
        page = 'list';
        search = q;
        open = null;
      }}
      onescape={() => search !== null && clearSearch()}
    />
    <Sidebar
      {email}
      {view}
      {counts}
      {health}
      {page}
      {draftCount}
      oncompose={() => openComposer(emptyDraft())}
      ondrafts={() => show('drafts')}
      ondiagnostics={() => show('diagnostics')}
      onselect={(v) => {
        view = v;
        show('list');
      }}
    />
    <section>
      {#if problem?.kind === 'signed_out'}
        <Banner>{strings.signedOut}<button onclick={signInAgain}>{strings.signInAgain}</button></Banner>
      {:else if problem?.kind === 'keychain'}
        <Banner>{strings.keychainFailed(problem.detail)}</Banner>
      {/if}
      {#if syncBusy}
        <Banner>{strings.syncBusy}</Banner>
      {/if}
      <Banner failures />
      <div class="stage">
        {#if page === 'diagnostics'}
          <Diagnostics />
        {:else if page === 'drafts'}
          <DraftsView />
        {:else}
        <ThreadList
          {view}
          {counts}
          {changed}
          active={!open && search === null}
          onview={(v) => (view = v)}
          onopen={(t) => (open = t)}
        />
        {/if}
        {#if search !== null}
          <SearchView query={search} active={!open} onopen={(h) => (open = h)} />
        {/if}
        {#if open}
          <ThreadView thrid={open.thrid} {changed} scope={search === null ? scopeOf(view) : undefined} onclose={() => (open = null)} />
        {/if}
      </div>
    </section>
  </div>
{/if}

<Toast />
<ComposeHost />
<ConfirmDialog />

<style>
  .app {
    height: 100vh;
    display: grid;
    grid-template-columns: 200px minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 1fr);
    grid-template-areas:
      'top top'
      'side main';
  }
  .stage {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  section {
    grid-area: main;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
</style>
