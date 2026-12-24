<script lang="ts">
  import { api } from './api';
  import Icon from './Icon.svelte';
  import { keyParts } from './keyParts';
  import { strings } from './strings';

  let {
    msgid,
    sender,
    source,
    onoffer,
  }: {
    msgid: string;
    /** Name or address of who wrote the mail, to mark it in the summary. */
    sender: string;
    /** What the reader sees of the mail, once its frame has sent it. */
    source: string | null;
    /** Makes the summary, when the user has to ask for it; `null` when there is nothing to ask for. */
    onoffer: (make: (() => void) | null) => void;
  } = $props();

  let busy = $state(false);
  /** The user asked, so silence would be no answer. */
  let failed = $state(false);
  /** From a model that read the mail: show it as text only. */
  let text = $state<string | null>(null);

  // First a kept summary, then one of `source`. No summary is normal, for
  // whatever reason: then nothing shows.
  $effect(() => {
    const [id, from] = [msgid, source];
    let open = true;
    let asked = true;
    const make = async (onRequest: boolean) => {
      if (from === null) return;
      onoffer(null);
      failed = false;
      busy = asked = true;
      const made = await api.summarize(id, from).catch(() => null);
      asked = false;
      if (!open) return;
      [text, busy, failed] = [made, false, onRequest && !made];
    };
    void (async () => {
      const found = await api.summary(id, from).catch(() => null);
      asked = false;
      if (!open) return;
      if (found?.kind === 'done') text = found.text;
      if (found?.kind !== 'possible' || from === null) return;
      if (found.onRequest) onoffer(() => void make(true));
      else void make(false);
    })();
    return () => {
      open = false;
      onoffer(null);
      if (asked) void api.stopSummary(id).catch(() => {});
    };
  });
</script>

{#if busy || text || failed}
  <section class="summary" aria-label={strings.summary.title} aria-busy={busy}>
    {#if text}
      <h3>
        <Icon name="summary" />
        {strings.summary.title}
      </h3>
      <!-- Text nodes only: the text never becomes markup. -->
      <p dir="auto">{#each keyParts(text, sender) as part, i (i)}{#if part.kind}<b class={part.kind}>{part.text}</b>{:else}{part.text}{/if}{/each}</p>
      <small>{strings.summary.done}</small>
    {:else}
      <small>{busy ? strings.summary.busy : strings.summary.failed}</small>
    {/if}
  </section>
{/if}

<style>
  .summary {
    margin-bottom: 20px;
    padding: 12px 16px;
    border-left: 3px solid var(--acc);
    border-radius: 4px 10px 10px 4px;
    background: var(--card);
  }
  h3 {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 0 6px;
    color: var(--accink);
    font-size: 13px;
    font-weight: 600;
  }
  h3 :global(.icon) {
    width: 15px;
    height: 15px;
  }
  p {
    margin: 0 0 8px;
    font-size: 16px;
    line-height: 1.55;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  b {
    color: var(--accink);
    font-weight: 600;
  }
  .fact {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--accbg);
    box-decoration-break: clone;
    -webkit-box-decoration-break: clone;
  }
  small {
    color: var(--mute);
    font-size: 13px;
  }
</style>
