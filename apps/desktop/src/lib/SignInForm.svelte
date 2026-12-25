<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Account, type SignInWays } from './api';
  import AppPasswordForm from './AppPasswordForm.svelte';
  import { signInError } from './signInError';
  import { strings } from './strings';

  /** Both ways to sign in. `email`: the account to sign in to again. */
  let { email = null, onsignedin }: { email?: string | null; onsignedin: (account: Account) => void } = $props();
  let checking = $state(false);
  /** Number of the Google sign-in that is waited for, or 0. It can wait for minutes, so the user may leave it. */
  let waiting = $state(0);
  let attempts = 0;
  let error = $state<string | null>(null);
  let ways = $state<SignInWays | null>(null);
  let withPassword = $state(false);

  onMount(async () => {
    ways = await api.signInWays().catch(() => ({ google: true, appPassword: false }));
    // Without a Google client file only an app password can work.
    withPassword = !ways.google || ways.appPassword;
  });

  async function google() {
    if (waiting) return;
    const mine = ++attempts;
    waiting = mine;
    error = null;
    try {
      onsignedin(await api.signIn());
    } catch (e) {
      if (waiting === mine) error = signInError(e);
    } finally {
      if (waiting === mine) waiting = 0;
    }
  }

  function choose(password: boolean) {
    if (checking) return;
    withPassword = password;
    waiting = 0;
    error = null;
  }

  function focus(node: HTMLButtonElement) {
    node.focus();
  }
</script>

<!-- aria-disabled, not disabled: a disabled button would lose the focus. -->
<div class="ways">
  {#if withPassword}
    <AppPasswordForm {email} bind:busy={checking} {onsignedin} />
    {#if ways?.google}
      <button class="other" onclick={() => choose(false)} aria-disabled={checking}>{strings.appPassword.useGoogle}</button>
    {/if}
  {:else if ways}
    <button class="google" onclick={google} aria-disabled={waiting > 0} use:focus>{waiting ? strings.signingIn : strings.signInButton}</button>
    <button class="other" onclick={() => choose(true)}>{strings.appPassword.use}</button>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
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
