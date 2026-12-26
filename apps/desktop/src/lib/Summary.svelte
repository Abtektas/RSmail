<script lang="ts">
  import { untrack } from 'svelte';
  import { api } from './api';
  import Icon from './Icon.svelte';
  import { keyParts } from './keyParts';
  import { strings } from './strings';

  let {
    msgid,
    sender,
    source,
    room,
    onoffer,
  }: {
    msgid: string;
    /** Name or address of who wrote the mail, to mark it in the summary. */
    sender: string;
    /** What the reader sees of the mail, once its frame has sent it. */
    source: string | null;
    /** The characters to keep free while the summary is not there; `null`: probably none comes. */
    room: number | null;
    /** Makes the summary, when the user has to ask for it; `null` when there is nothing to ask for. */
    onoffer: (make: (() => void) | null) => void;
  } = $props();

  // The card has its full height from the start, so that the mail under it
  // stays in its place when the summary comes.
  let free = $state(untrack(() => room));
  let busy = $state(untrack(() => room !== null));
  /** The card is there already: a line in it, not a gap that closes. */
  let failed = $state(false);
  /** From a model that read the mail: show it as text only. */
  let text = $state<string | null>(null);

  // First a kept summary, then one of `source`. Many mails get none: then
  // nothing shows.
  $effect(() => {
    const [id, from] = [msgid, source];
    let open = true;
    let asked = true;
    let late: ReturnType<typeof setTimeout> | undefined;
    const make = async () => {
      if (from === null) return;
      onoffer(null);
      failed = false;
      busy = asked = true;
      const made = await api.summarize(id, from).catch(() => null);
      asked = false;
      if (!open) return;
      [text, busy, failed] = [made, false, !made];
    };
    void (async () => {
      const found = await api.summary(id, from).catch(() => null);
      asked = false;
      if (!open) return;
      if (found?.kind === 'possible' && from !== null) {
        free = found.room;
        if (!found.onRequest) return void make();
        onoffer(() => void make());
      }
      if (found?.kind === 'done') text = found.text;
      // A mail can break our script in its frame: then no text comes.
      else if (from === null) return void (late = setTimeout(() => (busy = false), 3000));
      busy = false;
    })();
    return () => {
      open = false;
      clearTimeout(late);
      onoffer(null);
      if (asked) void api.stopSummary(id).catch(() => {});
    };
  });
</script>

{#if busy || text || failed}
  <section class="summary" aria-label={strings.summary.title} aria-busy={busy}>
    <h3>
      <Icon name="summary" />
      {strings.summary.title}
    </h3>
    <div class="text" data-room={'nnnn '.repeat((free ?? 0) / 5)}>
      {#if text}
        <!-- Text nodes only: the text never becomes markup. -->
        <p dir="auto">{#each keyParts(text, sender) as part, i (i)}{#if part.kind}<b class={part.kind}>{part.text}</b>{:else}{part.text}{/if}{/each}</p>
      {:else}
        <p class="state">{busy ? strings.summary.busy : strings.summary.failed}</p>
      {/if}
    </div>
    <small class={{ off: !text }}>{strings.summary.done}</small>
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
  .text {
    display: grid;
    margin-bottom: 8px;
    font-size: 16px;
    line-height: 1.55;
  }
  /* Unseen text of the usual length: it takes the room at any width. */
  .text::before {
    content: attr(data-room);
    grid-area: 1 / 1;
    visibility: hidden;
  }
  p {
    grid-area: 1 / 1;
    min-width: 0;
    margin: 0;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  .state {
    color: var(--mute);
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
  .off {
    visibility: hidden;
  }
  small {
    color: var(--mute);
    font-size: 13px;
  }
</style>
