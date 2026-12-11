<script lang="ts">
  import { api } from './lib/api';
  import { strings } from './lib/strings';

  let email = $state<string | null | undefined>(undefined);
  let error = $state<string | null>(null);
  let busy = $state(false);

  api.account().then((a) => (email = a));

  async function signIn() {
    busy = true;
    error = null;
    try {
      email = await api.signIn();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if email === undefined}
  <main></main>
{:else if email === null}
  <main class="signin">
    <h1>{strings.signInTitle}</h1>
    <button onclick={signIn} disabled={busy}>{busy ? strings.signingIn : strings.signInButton}</button>
    {#if error}<p class="error">{error}</p>{/if}
  </main>
{:else}
  <main><p>{strings.signedInAs(email)}</p></main>
{/if}
