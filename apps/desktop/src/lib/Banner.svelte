<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import { actionError, failureText } from './actions';
  import { onEvent } from './api';
  import { strings } from './strings';

  const SHOW_MS = 6000;

  /** `failures` makes this the failed-action banner: it shows the newest failure for 6 s and nothing otherwise. `calm`: good news, not a problem. */
  let { children, failures = false, calm = false }: { children?: Snippet; failures?: boolean; calm?: boolean } = $props();

  let failure = $state<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;

  function show(text: string) {
    clearTimeout(timer);
    failure = text;
    timer = setTimeout(() => (failure = null), SHOW_MS);
  }

  onMount(() => {
    if (!failures) return;
    const unsub = actionError.subscribe((e) => {
      if (!e) return;
      show(e.text);
      actionError.set(null);
    });
    // No event bridge (listen rejected): there is nothing to unlisten.
    const off = onEvent<{ kind: string; subject: string }>('op-failed', (p) =>
      show(failureText(p.kind, p.subject)),
    ).catch(() => null);
    const offSend = onEvent<{ draftId: string; reason: string }>('send-failed', (p) =>
      show(strings.sendFailed(p.reason)),
    ).catch(() => null);
    const offRetry = onEvent<{ draftId: string; reason: string }>('send-retrying', (p) =>
      show(strings.sendRetrying(p.reason)),
    ).catch(() => null);
    return () => {
      clearTimeout(timer);
      unsub();
      off.then((f) => f?.());
      offSend.then((f) => f?.());
      offRetry.then((f) => f?.());
    };
  });
</script>

{#if !failures}
  <div class={['banner', { calm }]} role="status">{@render children?.()}</div>
{:else if failure}
  <div class="banner" role="status">{failure}</div>
{/if}

<style>
  .banner {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 20px;
    background: var(--warnbg);
    color: var(--ink);
    border-bottom: 1px solid var(--line);
    font-size: 14px;
  }
  .calm {
    background: var(--accbg);
  }
  .banner :global(button) {
    margin-left: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    padding: 3px 10px;
  }
  .banner :global(button + button) {
    margin-left: 0;
  }
</style>
