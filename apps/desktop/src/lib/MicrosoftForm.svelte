<script lang="ts">
  import { untrack } from 'svelte';
  import type { MicrosoftClient } from './api';
  import { strings } from './strings';

  /** `known`: the registration that the account signs in with. */
  let {
    known = null,
    waiting,
    onsubmit,
  }: { known?: MicrosoftClient | null; waiting: boolean; onsubmit: (client: MicrosoftClient) => void } = $props();
  const text = strings.microsoft;
  let client = $state(untrack(() => known?.client ?? ''));
  let tenant = $state(untrack(() => known?.tenant ?? ''));

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!waiting) onsubmit({ client, tenant });
  }

  function focus(node: HTMLInputElement) {
    node.focus();
  }
</script>

<form onsubmit={submit}>
  <label>
    {text.client}
    <input type="text" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="microsoft-help" required bind:value={client} {@attach focus} />
  </label>
  <label>
    {text.tenant}
    <input type="text" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="microsoft-help" bind:value={tenant} />
  </label>
  <p id="microsoft-help">{text.help}</p>
  <!-- aria-disabled, not disabled: a disabled button would lose the focus. -->
  <button aria-disabled={waiting}>{waiting ? text.waiting : text.submit}</button>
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
    color: var(--mute);
  }
  button {
    border: 0;
    border-radius: 8px;
    padding: 9px 18px;
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  button[aria-disabled='true'] {
    opacity: 0.7;
  }
  button:focus-visible {
    outline-offset: 2px;
  }
</style>
