<script lang="ts">
  import { api } from './api';
  import { strings } from './strings';

  let {
    msgid,
    source,
    onoffer,
  }: {
    msgid: string;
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
      <p dir="auto">{text}</p>
      <small>{strings.summary.done}</small>
    {:else}
      <small>{busy ? strings.summary.busy : strings.summary.failed}</small>
    {/if}
  </section>
{/if}

<style>
  .summary {
    margin-bottom: 16px;
    padding: 2px 0 2px 12px;
    border-left: 3px solid var(--line);
  }
  p {
    margin: 0 0 2px;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  small {
    color: var(--mute);
    font-size: 13px;
  }
</style>
