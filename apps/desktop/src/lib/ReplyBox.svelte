<script lang="ts" module>
  import type { AttachmentRef, DraftDto } from './api';

  /** The quoted part of a fresh prefill: everything after the empty first paragraph. */
  export function splitQuote(html: string): string {
    return html.startsWith('<p></p>') ? html.slice('<p></p>'.length) : '';
  }

  /**
   * Reply ↔ reply all ↔ forward: the new prefill (`pre`), keeping the draft id,
   * the typed text and the files the user attached. `oldQuote` and
   * `oldPrefill` are what the previous mode brought in.
   */
  export function switchDraft(
    latest: DraftDto,
    oldQuote: string,
    oldPrefill: AttachmentRef[],
    pre: DraftDto,
  ): { draft: DraftDto; quote: string } {
    const typed =
      oldQuote && latest.html.endsWith(oldQuote) ? latest.html.slice(0, -oldQuote.length) : latest.html;
    const quote = splitQuote(pre.html);
    const own = latest.attachments.filter((a) => !oldPrefill.some((p) => p.blob === a.blob));
    return {
      draft: { ...pre, id: latest.id, html: typed + quote, attachments: [...own, ...pre.attachments] },
      quote,
    };
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Id } from './api';
  import Composer from './Composer.svelte';
  import { showSendToast } from './composeStore';
  import { strings } from './strings';

  type Mode = 'reply' | 'reply_all' | 'forward';

  let {
    msgid,
    mode = 'reply',
    onclose,
    onSent = showSendToast,
  }: {
    msgid: Id;
    mode?: Mode;
    onclose: () => void;
    onSent?: (outboxId: Id, draftId: Id) => void;
  } = $props();

  let current = $state<{ draft: DraftDto; quote: string; prefill: AttachmentRef[]; n: number; unsaved: boolean } | null>(
    null,
  );
  // svelte-ignore state_referenced_locally
  let active = $state<Mode>(mode);
  let latest: DraftDto | null = null;
  let error = $state<string | null>(null);

  function prefill(m: Mode): Promise<DraftDto> {
    return m === 'forward' ? api.newForward(msgid) : api.newReply(msgid, m === 'reply_all');
  }

  onMount(async () => {
    try {
      const pre = await prefill(active);
      latest = pre;
      current = { draft: pre, quote: splitQuote(pre.html), prefill: pre.attachments, n: 0, unsaved: false };
    } catch (e) {
      error = String(e);
    }
  });

  async function switchTo(m: Mode) {
    if (m === active || !current) return;
    try {
      const pre = await prefill(m);
      const { draft, quote } = switchDraft(latest ?? current.draft, current.quote, current.prefill, pre);
      latest = draft;
      active = m;
      current = { draft, quote, prefill: pre.attachments, n: current.n + 1, unsaved: true };
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="replybox">
  <div class="modes" role="group">
    <button aria-pressed={active === 'reply'} onclick={() => switchTo('reply')}>{strings.reply}</button>
    <button aria-pressed={active === 'reply_all'} onclick={() => switchTo('reply_all')}>{strings.replyAll}</button>
    <button aria-pressed={active === 'forward'} onclick={() => switchTo('forward')}>{strings.forward}</button>
  </div>
  {#if error}
    <p class="error">{error}</p>
  {/if}
  {#if current}
    {#key current.n}
      <Composer
        inline
        draft={current.draft}
        quote={current.quote}
        unsaved={current.unsaved}
        onchange={(d) => (latest = d)}
        onClose={onclose}
        {onSent}
      />
    {/key}
  {/if}
</div>

<style>
  .replybox {
    margin: 8px 0 24px;
  }
  .modes {
    display: flex;
    gap: 4px;
  }
  .modes button {
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--bg);
    color: var(--ink2);
    font: inherit;
    font-size: 13px;
    padding: 2px 10px;
  }
  .modes button[aria-pressed='true'] {
    background: var(--accbg);
    color: var(--accink);
    border-color: transparent;
  }
  .error {
    color: var(--warn);
    font-size: 13px;
  }
</style>
