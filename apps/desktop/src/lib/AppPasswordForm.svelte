<script lang="ts">
  import { api, type Account } from './api';
  import { signInError } from './signInError';
  import { strings } from './strings';

  /** `again`: the account to sign in to again; its address cannot be changed. */
  let {
    again = null,
    busy = $bindable(false),
    onsignedin,
  }: { again?: Account | null; busy?: boolean; onsignedin: (account: Account) => void } = $props();
  const text = strings.appPassword;
  let typed = $state('');
  let password = $state('');
  let error = $state<string | null>(null);

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy) return;
    busy = true;
    error = null;
    // The user can leave while Gmail is asked: the answer is still for this sign-in.
    const done = onsignedin;
    try {
      const account = await api.signInAppPassword(again?.number ?? null, again?.email ?? typed, password);
      password = '';
      done(account);
    } catch (e) {
      error = signInError(e);
    } finally {
      busy = false;
    }
  }

  function focus(node: HTMLInputElement) {
    node.focus();
  }
</script>

<form onsubmit={submit}>
  {#if again}
    <p class="account">{again.email}</p>
  {:else}
    <label>
      {text.email}
      <input type="text" inputmode="email" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder={text.emailExample} required bind:value={typed} {@attach focus} />
    </label>
  {/if}
  <label>
    {text.password}
    {#if again}
      <input type="password" autocomplete="off" aria-describedby="app-password-help" required bind:value={password} {@attach focus} />
    {:else}
      <input type="password" autocomplete="off" aria-describedby="app-password-help" required bind:value={password} />
    {/if}
  </label>
  <p class="help" id="app-password-help">
    {text.help}
    <button type="button" class="link" onclick={() => api.openLink(text.url).catch((e) => (error = String(e)))}>{text.create}</button>
  </p>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <!-- aria-disabled, not disabled: a disabled button would lose the focus. -->
  <button class="go" aria-disabled={busy}>{busy ? text.checking : text.submit}</button>
</form>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: 100%;
    text-align: left;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
    color: var(--ink2);
  }
  input {
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 8px 10px;
    background: var(--field);
    color: var(--ink);
    font: inherit;
    font-size: 14px;
  }
  input:focus-visible {
    outline: 2px solid var(--acc);
    outline-offset: -1px;
  }
  p {
    margin: 0;
    font-size: 13px;
  }
  .account {
    font-size: 14px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .help {
    color: var(--mute);
  }
  .error {
    color: var(--warn);
    overflow-wrap: anywhere;
  }
  .link {
    border: 0;
    padding: 0;
    background: none;
    color: var(--accink);
    text-decoration: underline;
  }
  .go {
    border: 0;
    border-radius: 8px;
    padding: 9px 18px;
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  .go[aria-disabled='true'] {
    opacity: 0.7;
  }
  button:focus-visible {
    outline-offset: 2px;
  }
</style>
