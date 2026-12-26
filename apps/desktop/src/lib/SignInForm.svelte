<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Account, type MicrosoftClient, type SignInWays } from './api';
  import AppPasswordForm from './AppPasswordForm.svelte';
  import MicrosoftForm from './MicrosoftForm.svelte';
  import { signInError } from './signInError';
  import { strings } from './strings';

  /** The ways to sign in. `again`: the account to sign in to again, not a new one. */
  let { again = null, onsignedin }: { again?: Account | null; onsignedin: (account: Account) => void } = $props();
  let checking = $state(false);
  /** Number of the browser sign-in that is waited for, or 0. It can wait for minutes, so the user may leave it. */
  let waiting = $state(0);
  let attempts = 0;
  let error = $state<string | null>(null);
  let ways = $state<SignInWays | null>(null);
  let way = $state<'google' | 'password' | 'microsoft'>('google');

  onMount(async () => {
    ways = await api.signInWays(again?.number ?? null).catch(() => ({ google: true, appPassword: false, microsoft: null }));
    // Without a Google client file only an app password can work at Google.
    if (ways.microsoft) way = 'microsoft';
    else if (!ways.google || ways.appPassword) way = 'password';
  });

  const google = () => browser(() => api.signIn(again?.number ?? null));
  const microsoft = (client: MicrosoftClient) => browser(() => api.signInMicrosoft(again?.number ?? null, client));

  async function browser(signIn: () => Promise<Account>) {
    if (waiting) return;
    const mine = ++attempts;
    waiting = mine;
    error = null;
    const done = onsignedin;
    try {
      done(await signIn());
    } catch (e) {
      if (waiting === mine) error = signInError(e);
    } finally {
      if (waiting === mine) waiting = 0;
    }
  }

  function choose(other: typeof way) {
    if (checking) return;
    way = other;
    waiting = 0;
    error = null;
  }

  function focus(node: HTMLButtonElement) {
    node.focus();
  }
</script>

<!-- aria-disabled, not disabled: a disabled button would lose the focus. -->
<div class="ways">
  {#if ways && way === 'microsoft'}
    <MicrosoftForm known={ways.microsoft} waiting={waiting > 0} onsubmit={microsoft} />
  {:else if way === 'password'}
    <AppPasswordForm {again} bind:busy={checking} {onsignedin} />
  {:else if ways}
    <button class="google" onclick={google} aria-disabled={waiting > 0} {@attach focus}>{waiting ? strings.signingIn : strings.signInButton}</button>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <!-- An account that is here stays with its provider. -->
  {#if ways && !ways.microsoft}
    {#if way !== 'google' && ways.google}
      <button class="other" onclick={() => choose('google')} aria-disabled={checking}>{strings.appPassword.useGoogle}</button>
    {/if}
    {#if way !== 'password'}
      <button class="other" onclick={() => choose('password')}>{strings.appPassword.use}</button>
    {/if}
    {#if way !== 'microsoft' && !again}
      <button class="other" onclick={() => choose('microsoft')} aria-disabled={checking}>{strings.microsoft.use}</button>
    {/if}
  {/if}
</div>

<style>
  .ways {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    width: 320px;
    max-width: 100%;
  }
  button {
    border: 0;
    border-radius: 8px;
    padding: 9px 18px;
  }
  button:focus-visible {
    outline-offset: 2px;
  }
  button[aria-disabled='true'] {
    opacity: 0.7;
  }
  .google {
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  .other {
    background: none;
    color: var(--accink);
  }
  .error {
    margin: 8px 0 0;
    color: var(--warn);
    text-align: center;
    overflow-wrap: anywhere;
  }
</style>
