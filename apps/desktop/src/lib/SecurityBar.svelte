<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Id, type Security } from './api';
  import { confirm } from './ConfirmDialog.svelte';
  import Icon from './Icon.svelte';
  import { CANCELLED, explain, smimeCode, withCard } from './smime';
  import { strings } from './strings';

  /** What S/MIME says about a mail, and the way to open an encrypted one. */
  let { msgid, security, onchange }: { msgid: Id; security: Security; onchange: () => void } = $props();

  const text = strings.smime;
  let busy = $state(false);
  let error = $state<string | null>(null);
  const locked = $derived(security.encrypted && !security.open);
  const signature = $derived(security.signature);
  const bad = $derived(signature?.trust === 'broken' || signature?.trust === 'other-sender');

  onMount(() => {
    // A card that is unlocked opens it without a word.
    if (locked) void unlock(false);
  });

  async function unlock(ask: boolean) {
    if (busy) return;
    busy = true;
    error = null;
    try {
      if (ask) await withCard((key) => api.openEncrypted(msgid, key));
      else await api.openEncrypted(msgid, { pin: null, pad: false });
      onchange();
    } catch (e) {
      const waits = smimeCode(e) === 'pin' || smimeCode(e) === 'pin-pad';
      if (e !== CANCELLED && !waits) error = explain(e);
    } finally {
      busy = false;
    }
  }

  async function trust() {
    if (!signature) return;
    const ok = await confirm({
      title: text.trustTitle(signature.email),
      body: text.trustBody(signature.name, signature.issuer),
      ok: text.trust,
    });
    if (!ok) return;
    try {
      await api.trustSigner(msgid);
      onchange();
    } catch (e) {
      error = explain(e);
    }
  }
</script>

{#if locked}
  <div class="locked">
    <Icon name="lock" />
    <p>{text.locked}</p>
    {#if error}<p class="warn" role="alert">{error}</p>{/if}
    <button disabled={busy} onclick={() => unlock(true)}>{busy ? text.reading : text.open}</button>
  </div>
{:else}
  <div class={['notice', { bad }]}>
    <Icon name={bad || security.problem ? 'warning' : security.encrypted ? 'lock' : 'seal'} />
    <span>
      {#if security.problem}
        {text.unreadable}
      {:else}
        {#if security.encrypted}{text.encrypted}{/if}
        {#if signature}
          {#if signature.trust === 'good'}
            {text.signedBy(signature.name, signature.issuer)}
          {:else if signature.trust === 'unknown-issuer'}
            {text.unknownIssuer(signature.name, signature.issuer)}
          {:else if signature.trust === 'other-sender'}
            {text.otherSender(signature.email || signature.name)}
          {:else if signature.trust === 'broken'}
            {text.brokenSignature}
          {:else}
            {text.uncheckedSignature}
          {/if}
        {/if}
      {/if}
      {#if error}<span class="warn" role="alert">{error}</span>{/if}
    </span>
    {#if signature?.trust === 'unknown-issuer'}<button onclick={trust}>{text.trustSender}</button>{/if}
  </div>
{/if}

<style>
  .locked {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 28px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--list);
    color: var(--ink2);
    text-align: center;
  }
  p {
    margin: 0;
  }
  .locked button {
    border: 0;
    border-radius: 8px;
    padding: 8px 18px;
    background: var(--acc);
    color: var(--onacc);
    font-weight: 600;
  }
  .locked button:disabled {
    opacity: 0.7;
  }
  .warn,
  .bad {
    color: var(--warn);
  }
</style>
