<script lang="ts">
  import { typingIn } from './keys';
  import { api, type ActionName, type BodyInfo, type Message, type Scope, type ThreadDetail } from './api';
  import { performReporting, toolbarActions } from './actions';
  import { ACTION_ICONS } from './actionIcons';
  import { formatFullDate, formatListDate, senderAddress, senderNames } from './format';
  import { linkMismatch } from './frameMessages';
  import Attachments from './Attachments.svelte';
  import ReplyBox from './ReplyBox.svelte';
  import MessageFrame from './MessageFrame.svelte';
  import { strings } from './strings';

  let { thrid, scope, onclose }: { thrid: string; scope?: Scope; onclose: () => void } = $props();

  type Body = { state: 'loading' } | { state: 'failed' } | { state: 'ready'; info: BodyInfo };

  let thread = $state<ThreadDetail | null>(null);
  let expanded = $state<Record<string, boolean>>({});
  let bodies = $state<Record<string, Body>>({});
  let plain = $state<Record<string, boolean>>({});
  let images = $state<Record<string, boolean>>({});
  let confirmLink = $state<{ url: string; text: string } | null>(null);
  /** The reply box under the last message; `n` reopens it on each button press. */
  let reply = $state<{ mode: 'reply' | 'reply_all' | 'forward'; n: number } | null>(null);

  function startReply(mode: 'reply' | 'reply_all' | 'forward') {
    reply = { mode, n: (reply?.n ?? 0) + 1 };
  }
  const now = new Date();

  $effect(() => {
    const id = thrid;
    thread = null;
    reply = null;
    expanded = {};
    bodies = {};
    api.getThread(id).then((t) => {
      if (id !== thrid) return;
      thread = t;
      // Once per opened thread: later `threads-changed` reloads do not re-run this effect.
      if (t.messages.some((m) => m.unread)) api.markRead(id).catch(() => {});
      const newest = t.messages.at(-1);
      if (newest) open(newest);
    });
  });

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

  function onlink(url: string, text: string) {
    if (linkMismatch(text, url)) confirmLink = { url, text };
    else api.openLink(url);
  }

  async function allow(m: Message) {
    await api.allowSender(senderAddress(m.from));
    images[m.msgid] = true;
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || typingIn(e.target)) return;
    e.preventDefault();
    if (confirmLink) confirmLink = null;
    else onclose();
  }
</script>

<svelte:window {onkeydown} />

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
        <button class="text" onclick={() => startReply('reply')}>{strings.reply}</button>
        <button class="text" onclick={() => startReply('reply_all')}>{strings.replyAll}</button>
        <button class="text" onclick={() => startReply('forward')}>{strings.forward}</button>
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
              <b>{senderNames(m.from)}</b>
              <span class="addr">{senderAddress(m.from)}</span>
              {#if m.to.length}<div class="to">{strings.to} {senderNames(m.to.join(', '))}</div>{/if}
            </div>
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
                  <button onclick={() => allow(m)}>{strings.alwaysFor(senderAddress(m.from))}</button>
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
          <b>{senderNames(m.from)}</b>
          <span class="snip">{m.snippet ?? ''}</span>
          <time class="tabular">{formatListDate(m.date, now)}</time>
        </button>
      {/if}
    {/each}
    {#if reply && thread.messages.length > 0}
      {#key reply.n}
        <ReplyBox msgid={thread.messages[thread.messages.length - 1].msgid} mode={reply.mode} onclose={() => (reply = null)} />
      {/key}
    {/if}
  {/if}
</article>

{#if confirmLink}
  <div class="scrim" role="presentation" onclick={() => (confirmLink = null)}>
    <div class="dialog" role="alertdialog" aria-modal="true" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
      <h2>{strings.linkMismatchTitle}</h2>
      <p>{strings.linkMismatchBody(confirmLink.text.trim(), confirmLink.url)}</p>
      <div class="actions">
        <button onclick={() => (confirmLink = null)}>{strings.cancel}</button>
        <button
          class="danger"
          onclick={() => {
            api.openLink(confirmLink!.url);
            confirmLink = null;
          }}>{strings.openAnyway}</button
        >
      </div>
    </div>
  </div>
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
  .tools button,
  .fail button,
  .actions button {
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
  .scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.35);
    display: grid;
    place-items: center;
    z-index: 10;
  }
  .dialog {
    background: var(--bg);
    border-radius: 12px;
    padding: 18px 20px;
    max-width: 440px;
    box-shadow: 0 20px 50px rgba(0, 0, 0, 0.35);
    overflow-wrap: anywhere;
  }
  .dialog h2 {
    margin: 0 0 6px;
    font-size: 16px;
  }
  .dialog p {
    margin: 0 0 16px;
    color: var(--ink2);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .danger {
    color: var(--warn) !important;
  }
</style>
