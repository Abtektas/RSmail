<script lang="ts" module>
  import type { Mac, SettingsChange, Settings } from '../api';

  /** What each page of the screen gets. */
  export interface PageProps {
    settings: Settings;
    mac: Mac;
    /** Applies and saves a change; a failure shows over the page. */
    change: (change: SettingsChange) => Promise<void>;
    /** Runs a command; a failure shows over the page. */
    run: (command: () => Promise<unknown>) => Promise<void>;
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { api, onEvent } from '../api';
  import { accounts } from '../accounts';
  import { appearance } from '../appearance';
  import { linux } from '../platform';
  import { strings } from '../strings';
  import Accounts from './Accounts.svelte';
  import General from './General.svelte';
  import Mail from './Mail.svelte';
  import Encryption from './Encryption.svelte';
  import Summaries from './Summaries.svelte';
  import Translation from './Translation.svelte';
  import Advanced from './Advanced.svelte';

  let { email }: { email: string } = $props();

  const text = strings.prefs;
  const PAGES = { general: General, accounts: Accounts, mail: Mail, summaries: Summaries, translation: Translation, encryption: Encryption, advanced: Advanced };
  type Name = keyof typeof PAGES;
  // The first two are made by macOS; the app there cannot load the library of a smart card.
  const names = (Object.keys(PAGES) as Name[]).filter((n) =>
    linux ? n !== 'summaries' && n !== 'translation' : n !== 'encryption',
  );

  let page = $state<Name>('general');
  const Page = $derived(PAGES[page]);
  let settings = $state<Settings | null>(null);
  let mac = $state<Mac | null>(null);
  let error = $state<string | null>(null);

  /** Changes on their way: what is read meanwhile can be older than what shows. */
  let changing = 0;
  let last = 0;

  async function load() {
    const mine = ++last;
    try {
      const read = await api.settings();
      if (mine === last && !changing) [settings, mac] = read;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    // The tray menu has some of the switches too.
    const off = onEvent('settings-changed', () => void load()).catch(() => null);
    return () => void off.then((off) => off?.());
  });

  async function run(command: () => Promise<unknown>) {
    try {
      await command();
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  async function change(part: SettingsChange) {
    if (!settings) return;
    // Shown at once; it holds until the app quits even when it cannot be saved.
    settings = { ...settings, ...part };
    if (part.appearance) appearance.set(part.appearance);
    changing++;
    await run(() => api.changeSettings(part));
    if (!--changing) await load();
  }

  /** The arrow keys go through the tabs, as in every tab bar. */
  function onkeydown(e: KeyboardEvent) {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    page = names[(names.indexOf(page) + step + names.length) % names.length];
    document.getElementById(`tab-${page}`)?.focus();
  }
</script>

<div class="settings">
  <h1>{strings.settings}</h1>
  {#if $accounts.length < 2}<p>{strings.signedInAs(email)}</p>{/if}
  <div class="tabs" role="tablist" aria-label={strings.settings} tabindex="-1" {onkeydown}>
    {#each names as name (name)}
      <button
        id="tab-{name}"
        role="tab"
        aria-selected={page === name}
        aria-controls="settings-page"
        tabindex={page === name ? 0 : -1}
        onclick={() => (page = name)}>{text.pages[name]}</button
      >
    {/each}
  </div>
  {#if error}<p class="warn" role="alert">{error}</p>{/if}
  <div id="settings-page" role="tabpanel" aria-labelledby="tab-{page}">
    {#if settings && mac}<Page {settings} {mac} {change} {run} />{/if}
  </div>
</div>

<style>
  .settings {
    width: 100%;
    max-width: 680px;
    margin: 0 auto;
    padding: 20px 24px 40px;
  }
  h1 {
    margin: 0;
    font-size: 24px;
    letter-spacing: -0.015em;
  }
  p {
    margin: 0;
    color: var(--mute);
    font-size: 13px;
  }
  .warn {
    margin-top: 10px;
    color: var(--warn);
  }
  .tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 0 20px;
    margin-top: 18px;
    border-bottom: 1px solid var(--line);
  }
  .tabs button {
    padding: 8px 0;
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--mute);
  }
  .tabs button:hover {
    color: var(--ink);
  }
  .tabs button[aria-selected='true'] {
    border-color: var(--acc);
    color: var(--ink);
    font-weight: 600;
  }
  .settings :global(h2) {
    margin: 26px 0 2px;
    font-size: 15px;
  }
</style>
