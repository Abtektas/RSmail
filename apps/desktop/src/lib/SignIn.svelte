<script lang="ts">
  import { api } from './api';
  import { strings } from './strings';

  let { onsignedin }: { onsignedin: (email: string) => void } = $props();
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function signIn() {
    busy = true;
    error = null;
    try {
      onsignedin(await api.signIn());
    } catch (e) {
      error = String(e) === 'missing-client-secret' ? strings.missingClientSecret : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<main data-tauri-drag-region>
  <h1>{strings.appName}</h1>
  <p>{strings.signInTitle}</p>
  <button onclick={signIn} disabled={busy}>{busy ? strings.signingIn : strings.signInButton}</button>
  {#if error}<p class="error">{error}</p>{/if}
</main>

<style>
  main {
    height: 100vh;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    text-align: center;
  }
  h1 {
    font: 600 28px/1.15 -apple-system, BlinkMacSystemFont, 'SF Pro Display', system-ui, sans-serif;
    letter-spacing: -0.015em;
    margin: 0;
  }
  p {
    margin: 0 0 14px;
    color: var(--mute);
  }
  button:focus-visible {
    outline-offset: 2px;
  }
  button {
    border: 0;
    border-radius: 8px;
    padding: 9px 18px;
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  button:disabled {
    opacity: 0.7;
  }
  .error {
    margin-top: 14px;
    max-width: 52ch;
    color: var(--warn);
  }
</style>
