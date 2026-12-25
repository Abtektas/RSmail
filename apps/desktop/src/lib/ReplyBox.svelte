<script lang="ts" module>
  import type { AttachmentRef, DraftDto } from './api';
  import { splitQuote } from './compose';

  /**
   * Reply ↔ reply all ↔ forward: the new prefill (`pre`), keeping the draft id,
   * the typed text, the sender and the files the user attached. `oldQuote` and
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
    const { quote } = splitQuote(pre.html);
    const own = latest.attachments.filter((a) => !oldPrefill.some((p) => p.blob === a.blob));
    return {
      draft: {
        ...pre,
        id: latest.id,
        rev: latest.rev,
        from: latest.from,
        removed: latest.removed,
        html: typed + quote,
        attachments: [...own, ...pre.attachments],
      },
      quote,
    };
  }
</script>

<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, type Id, type Sending } from './api';
  import Composer from './Composer.svelte';
  import Icon from './Icon.svelte';
  import { showSendToast } from './composeStore';
  import { strings } from './strings';

  type Mode = 'reply' | 'reply_all' | 'forward';

  let {
    msgid,
    mode = 'reply',
    check = false,
    onclose,
    onSent = showSendToast,
  }: {
    msgid: Id;
    mode?: Mode;
    /** The mail can hold text that its reader did not see. */
    check?: boolean;
    onclose: () => void;
    onSent?: (sending: Sending, draftId: Id) => void;
  } = $props();

  let current = $state<{ draft: DraftDto; quote: string; prefill: AttachmentRef[]; n: number; unsaved: boolean; caret?: number | null } | null>(
    null,
  );
  // svelte-ignore state_referenced_locally
  let active = $state<Mode>(mode);
  let panel = $state<ReturnType<typeof Composer>>();
  let error = $state<string | null>(null);
  let box: HTMLDivElement;

  function prefill(m: Mode): Promise<DraftDto> {
    return m === 'forward' ? api.newForward(msgid) : api.newReply(msgid, m === 'reply_all');
  }

  async function start() {
    error = null;
    try {
      const pre = await prefill(active);
      current = { draft: pre, quote: splitQuote(pre.html).quote, prefill: pre.attachments, n: 0, unsaved: false };
    } catch (e) {
      error = String(e);
    }
    // It opens below the mail, out of sight; only a composer with a recipient takes the focus and scrolls.
    await tick();
    box?.scrollIntoView({ block: 'start' });
  }
  onMount(start);

  function reload(draft: DraftDto, caret?: number | null) {
    if (!current) return;
    current = { ...current, draft, quote: splitQuote(draft.html).quote, n: current.n + 1, unsaved: false, caret };
  }

  async function switchTo(m: Mode) {
    if (!current) {
      // The first try failed, perhaps offline: any of the buttons tries again.
      if (!error) return;
      active = m;
      return start();
    }
    if (m === active) return;
    try {
      const pre = await prefill(m);
      // The old panel saves first: the new one goes on from that revision.
      const latest = (await panel?.release()) ?? current.draft;
      const { draft, quote } = switchDraft(latest, current.quote, current.prefill, pre);
      active = m;
      current = { draft, quote, prefill: pre.attachments, n: current.n + 1, unsaved: true };
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="replybox" bind:this={box}>
  <div class="modes" role="group">
    <button aria-pressed={active === 'reply'} onclick={() => switchTo('reply')}><Icon name="reply" />{strings.reply}</button>
    <button aria-pressed={active === 'reply_all'} onclick={() => switchTo('reply_all')}><Icon name="reply_all" />{strings.replyAll}</button>
    <button aria-pressed={active === 'forward'} onclick={() => switchTo('forward')}><Icon name="forward" />{strings.forward}</button>
  </div>
  {#if error}
    <p class="error">{error}</p>
  {/if}
  {#if current}
    {#key current.n}
      <Composer
        bind:this={panel}
        inline
        draft={current.draft}
        quote={current.quote}
        {check}
        unsaved={current.unsaved}
        caret={current.caret}
        onreload={reload}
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
  .modes :global(.icon) {
    width: 15px;
    height: 15px;
  }
  .modes {
    display: flex;
    gap: 6px;
  }
  .modes button {
    border: 1px solid var(--line);
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    border-radius: 15px;
    background: var(--bg);
    color: var(--ink2);
    font: inherit;
    font-size: 13px;
    padding: 0 13px;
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
