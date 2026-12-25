<script lang="ts">
  import type { Account } from './api';
  import SignInForm from './SignInForm.svelte';
  import { strings } from './strings';

  let { onsignedin }: { onsignedin: (account: Account) => void } = $props();
</script>

<main data-tauri-drag-region>
  <h1>{strings.appName}</h1>
  <p>{strings.signInTitle}</p>
  <SignInForm {onsignedin} />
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
</style>
