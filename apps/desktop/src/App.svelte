<script lang="ts">
  import { onMount } from 'svelte';
  import { api, onEvent, type Counts, type Health, type View } from './lib/api';
  import { strings } from './lib/strings';
  import Banner from './lib/Banner.svelte';
  import Sidebar from './lib/Sidebar.svelte';
  import SignIn from './lib/SignIn.svelte';
  import ThreadList from './lib/ThreadList.svelte';
  import ThreadView from './lib/ThreadView.svelte';
  import TitleBar from './lib/TitleBar.svelte';
  import type { Thread } from './lib/api';

  let email = $state<string | null | undefined>(undefined);
  let view = $state<View>('primary');
  let counts = $state<Counts | null>(null);
  let health = $state<Health | null>(null);
  let signedOut = $state(false);
  let syncBusy = $state(false);
  let query = $state('');
  let changed = $state(0);
  let open = $state<Thread | null>(null);

  async function refresh() {
    if (!email) return;
    [counts, health] = await Promise.all([api.unreadCounts(), api.health()]);
    syncBusy ||= health.syncBusy;
  }

  onMount(() => {
    const offs = [
      onEvent('auth-required', () => (signedOut = true)),
      onEvent('sync-busy', () => (syncBusy = true)),
      onEvent<Health>('sync-status', (h) => (health = h)),
      onEvent('threads-changed', () => {
        changed++;
        refresh();
      }),
      onEvent('new-mail', refresh),
    ];
    api.account().then((a) => {
      email = a;
      refresh();
    });
    const tick = setInterval(() => (health = health && { ...health }), 30_000);
    return () => {
      clearInterval(tick);
      offs.forEach((p) => p.then((off) => off()));
    };
  });

  async function signInAgain() {
    try {
      email = await api.signIn();
      signedOut = false;
      refresh();
    } catch {
      // The banner stays; the user can try again.
    }
  }
</script>

{#if email === null}
  <SignIn
    onsignedin={(e) => {
      email = e;
      refresh();
    }}
  />
{:else if email}
  <div class="app">
    <TitleBar bind:value={query} />
    <Sidebar
      {email}
      {view}
      {counts}
      {health}
      onselect={(v) => {
        view = v;
        open = null;
      }}
    />
    <section>
      {#if signedOut}
        <Banner>{strings.signedOut}<button onclick={signInAgain}>{strings.signInAgain}</button></Banner>
      {/if}
      {#if syncBusy}
        <Banner>{strings.syncBusy}</Banner>
      {/if}
      <div class="stage">
        <ThreadList {view} {counts} {changed} active={!open} onview={(v) => (view = v)} onopen={(t) => (open = t)} />
        {#if open}
          <ThreadView thrid={open.thrid} onclose={() => (open = null)} />
        {/if}
      </div>
    </section>
  </div>
{/if}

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
