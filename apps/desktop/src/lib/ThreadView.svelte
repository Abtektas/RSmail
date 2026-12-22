<script lang="ts">
  import { untrack } from 'svelte';
  import { typingIn } from './keys';
  import { api, type ActionName, type BodyInfo, type Message, type Scope, type ThreadDetail } from './api';
  import { performReporting, toolbarActions } from './actions';
  import { ACTION_ICONS } from './actionIcons';
  import { formatFullDate, formatListDate, senderName, senderNames } from './format';
  import { linkTarget, type LinkTarget } from './linkTarget';
  import Attachments from './Attachments.svelte';
  import LinkDialog from './LinkDialog.svelte';
  import ReplyBox from './ReplyBox.svelte';
  import MessageFrame from './MessageFrame.svelte';
  import { openSaved } from './composeStore';
  import { strings } from './strings';
  import { showToast } from './toast';
  import { today } from './today';

  let {
    thrid,
    scope,
    changed = 0,
    onclose,
  }: {
    thrid: string;
    scope?: Scope;
    /** Grows each time a thread changed. */
    changed?: number;
    onclose: () => void;
  } = $props();

  type Body = { state: 'loading' } | { state: 'failed' } | { state: 'ready'; info: BodyInfo };

  let thread = $state<ThreadDetail | null>(null);
  let expanded = $state<Record<string, boolean>>({});
  let bodies = $state<Record<string, Body>>({});
  let plain = $state<Record<string, boolean>>({});
  let images = $state<Record<string, boolean>>({});
  let confirmLink = $state<LinkTarget | null>(null);
  /** The reply box under the last message; `n` reopens it on each button press. */
  let reply = $state<{ mode: 'reply' | 'reply_all' | 'forward'; n: number } | null>(null);

  function startReply(mode: 'reply' | 'reply_all' | 'forward') {
    reply = { mode, n: (reply?.n ?? 0) + 1 };
  }
  /** A reply answers the last mail, not a draft under it. */
  const answered = $derived(thread?.messages.filter((m) => !m.draft).at(-1));

  async function edit(m: Message) {
    const draft = await api.draftOfMessage(m.msgid).catch(() => null);
    if (draft) openSaved(draft);
    else showToast(strings.draftNotReady, null);
  }
  const now = $derived(new Date($today));

  /** Messages shown while the window had the focus. Marking the thread
   * unread must not be undone by the reload that follows. */
  let seen = new Set<string>();

  /** By value: opening the thread that is already open must not reset it. */
  const current = $derived(thrid);

  $effect(() => {
    const id = current;
    seen = new Set();
    thread = null;
    reply = null;
    expanded = {};
    bodies = {};
    confirmLink = null;
    api.getThread(id).then((t) => {
      if (id !== thrid) return;
      thread = t;
      for (const m of t.messages) seen.add(m.msgid);
      if (t.messages.some((m) => m.unread)) api.markRead(id).catch(() => {});
      const newest = t.messages.at(-1);
      if (newest) open(newest);
    });
  });

  $effect(() => {
    if (changed) untrack(update);
  });

  /** Shows mail that came in since, and marks it read once it can be seen. */
  async function update() {
    const id = thrid;
    if (!thread) return;
    const t = await api.getThread(id).catch(() => null);
    if (!t || id !== thrid || !thread) return;
    const known = new Set(thread.messages.map((m) => m.msgid));
    thread = t;
    const newest = t.messages.at(-1);
    if (newest && !known.has(newest.msgid)) open(newest);
    if (!document.hasFocus()) return;
    if (t.messages.some((m) => m.unread && !seen.has(m.msgid))) api.markRead(id).catch(() => {});
    for (const m of t.messages) seen.add(m.msgid);
  }

  function open(m: Message) {
    expanded[m.msgid] = true;
    const b = bodies[m.msgid];
    if (!b || b.state === 'failed') load(m.msgid);
  }

  async function load(msgid: string) {
    bodies[msgid] = { state: 'loading' };
    try {
      bodies[msgid] = { state: 'ready', info: await api.loadBody(msgid) };
    } catch {
      bodies[msgid] = { state: 'failed' };
    }
  }

  const CLOSING: ActionName[] = ['archive', 'trash', 'spam', 'restore', 'not_spam', 'delete_forever'];

  async function act(action: ActionName) {
    if (!thread) return;
    const subject = thread.subject || strings.noSubject;
    const done = await performReporting(thrid, scope ?? thread.scope, action, subject);
    if (done && CLOSING.includes(action)) onclose();
  }

  // Every link asks first: mail CSS and markup decide what the reader sees,
  // so only the real target, shown outside the frame, can be trusted.
  function onlink(url: string) {
    confirmLink = linkTarget(url);
  }

  function answerLink(ok: boolean) {
    if (ok && confirmLink) api.openLink(confirmLink.url);
    confirmLink = null;
  }

  async function allow(m: Message) {
    if (!m.from.address) return;
    await api.allowSender(m.from.address);
    images[m.msgid] = true;
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || typingIn(e.target)) return;
    e.preventDefault();
    onclose();
  }
</script>

<svelte:window {onkeydown} onfocus={update} />

<article>
  <div class="bar">
    <button class="back" onclick={onclose} aria-label={strings.back}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M15 18l-6-6 6-6" /></svg>
    </button>
    <h1>{thread?.subject || (thread ? strings.noSubject : '')}</h1>
    {#if thread}
      <div class="toolbar">
        {#each toolbarActions(scope ?? thread.scope) as a (a)}
          <button class="back" title={strings.actionTips[a]} aria-label={strings.actionTips[a]} onclick={() => act(a)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">{#each ACTION_ICONS[a] as d}<path {d} />{/each}</svg>
          </button>
        {/each}
        {#if answered}
          <button class="text" onclick={() => startReply('reply')}>{strings.reply}</button>
          <button class="text" onclick={() => startReply('reply_all')}>{strings.replyAll}</button>
          <button class="text" onclick={() => startReply('forward')}>{strings.forward}</button>
        {/if}
      </div>
    {/if}
  </div>
  {#if thread}
    {#each thread.messages as m (m.msgid)}
      {@const body = bodies[m.msgid]}
      {#if expanded[m.msgid]}
        <section class="msg">
          <header>
            <div class="who">
              <!-- bdi: a bidi control in the name must not reorder the address. -->
              {#if m.draft}<span class="draft">{strings.draftLabel}</span>{/if}
              <b><bdi>{senderName(m.from)}</bdi></b>
              {#if m.from.address}<span class="addr"><bdi>{m.from.address}</bdi></span>{/if}
              {#if m.to.length}<div class="to">{strings.to} {senderNames(m.to.join(', '))}</div>{/if}
            </div>
            {#if m.draft}<button class="edit" onclick={() => edit(m)}>{strings.editDraft}</button>{/if}
            <time class="tabular">{formatFullDate(m.date)}</time>
          </header>
          {#if !body || body.state === 'loading'}
            <p class="note">{strings.loadingBody}</p>
          {:else if body.state === 'failed'}
            <p class="note fail">
              {strings.bodyFailed}
              <button onclick={() => load(m.msgid)}>{strings.retry}</button>
            </p>
          {:else}
            <div class="tools">
              <button onclick={() => (plain[m.msgid] = !plain[m.msgid])}>
                {plain[m.msgid] ? strings.formatted : strings.plainText}
              </button>
              {#if body.info.remoteCount > 0 && !images[m.msgid] && !plain[m.msgid]}
                <span class="blocked">{strings.imagesBlocked(body.info.remoteCount)}</span>
                <!-- Spam never loads remote content (Rust refuses it too). -->
                {#if !body.info.spam}
                  <button onclick={() => (images[m.msgid] = true)}>{strings.showImages}</button>
                  {#if m.from.address}
                    <button onclick={() => allow(m)}>{strings.alwaysFor(m.from.address)}</button>
                  {/if}
                {/if}
              {/if}
            </div>
            <MessageFrame msgid={m.msgid} plain={!!plain[m.msgid]} images={!!images[m.msgid]} {onlink} />
            {#if body.info.attachments.length}
              <Attachments msgid={m.msgid} items={body.info.attachments} />
            {/if}
          {/if}
        </section>
      {:else}
        <button class="collapsed" onclick={() => open(m)}>
          <b>{#if m.draft}<span class="draft">{strings.draftLabel}</span>{/if}<bdi>{senderName(m.from)}</bdi></b>
          <span class="snip">{m.snippet ?? ''}</span>
          <time class="tabular">{formatListDate(m.date, now)}</time>
        </button>
      {/if}
    {/each}
    {#if reply && answered}
      {#key reply.n}
        <ReplyBox msgid={answered.msgid} mode={reply.mode} onclose={() => (reply = null)} />
      {/key}
    {/if}
  {/if}
</article>

{#if confirmLink}
  <LinkDialog target={confirmLink} onanswer={answerLink} />
{/if}

<style>
  article {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    background: var(--bg);
    padding: 0 24px 40px;
    -webkit-user-select: text;
    user-select: text;
  }
  .bar {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 14px 0 12px;
    background: var(--bg);
  }
  .back {
    flex: none;
    width: 30px;
    height: 30px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
    display: grid;
    place-items: center;
  }
  .back:hover {
    background: var(--hover);
  }
  .back svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
  }
  .toolbar .text {
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--bg);
    color: var(--ink2);
    font: inherit;
    font-size: 13px;
    padding: 2px 10px;
    margin-left: 4px;
  }
  .toolbar {
    margin-left: auto;
    display: flex;
    gap: 2px;
  }
  h1 {
    margin: 0;
    font: 600 21px/1.3 -apple-system, BlinkMacSystemFont, 'SF Pro Display', system-ui, sans-serif;
    letter-spacing: -0.01em;
  }
  .msg {
    border-top: 1px solid var(--line);
    padding: 16px 0 8px;
  }
  header {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 10px;
  }
  .addr {
    color: var(--mute);
    font-size: 13px;
    margin-left: 6px;
  }
  .to {
    color: var(--mute);
    font-size: 13px;
  }
  time {
    color: var(--mute);
    font-size: 13px;
    white-space: nowrap;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
    font-size: 13px;
  }
  .draft {
    margin-right: 6px;
    color: var(--warn);
    font-size: 13px;
    font-weight: 600;
  }
  .edit {
    align-self: flex-start;
    margin-left: auto;
  }
  .edit,
  .tools button,
  .fail button {
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    padding: 2px 10px;
    font-size: 13px;
    color: var(--ink2);
  }
  .tools button:hover {
    background: var(--hover);
  }
  .blocked {
    color: var(--mute);
    margin-left: 6px;
  }
  .note {
    color: var(--mute);
    font-size: 16px;
  }
  .fail {
    color: var(--warn);
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .collapsed {
    display: grid;
    grid-template-columns: 180px minmax(0, 1fr) auto;
    gap: 16px;
    width: 100%;
    text-align: left;
    border: 0;
    border-top: 1px solid var(--line);
    background: transparent;
    padding: 11px 0;
    color: var(--ink2);
  }
  .collapsed:hover {
    background: var(--hover);
  }
  .collapsed > * {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .collapsed b {
    font-weight: 600;
  }
  .snip {
    color: var(--mute);
  }
</style>
