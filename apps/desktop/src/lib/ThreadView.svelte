<script lang="ts">
  import { untrack } from 'svelte';
  import { typingIn } from './keys';
  import { appearance } from './appearance';
  import { api, type ActionName, type BodyInfo, type Id, type Message, type Scope, type ThreadDetail } from './api';
  import { performReporting, reportActionError, toolbarActions } from './actions';
  import { ACTION_ICONS } from './actionIcons';
  import { formatFullDate, formatListDate, senderName, senderNames } from './format';
  import { linkTarget, shownAddress, type LinkTarget } from './linkTarget';
  import Attachments from './Attachments.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import LinkDialog from './LinkDialog.svelte';
  import ReplyBox from './ReplyBox.svelte';
  import SecurityBar from './SecurityBar.svelte';
  import MessageFrame from './MessageFrame.svelte';
  import { openSaved } from './composeStore';
  import { strings } from './strings';
  import { showToast } from './toast';
  import { today } from './today';
  import Summary from './Summary.svelte';
  import TranslationBar, { type Shown } from './TranslationBar.svelte';
  import type { PaletteItem } from './Palette.svelte';

  let {
    thrid,
    scope,
    changed = 0,
    back = true,
    onreply = () => {},
    oncommands,
    onclose,
  }: {
    thrid: string;
    scope?: Scope;
    /** Grows each time a thread changed. */
    changed?: number;
    /** Covers the list, so it needs a way back. */
    back?: boolean;
    /** A reply box opened or closed. */
    onreply?: (open: boolean) => void;
    /** Shows the list of commands. */
    oncommands?: () => void;
    onclose: () => void;
  } = $props();

  type Body = { state: 'loading' } | { state: 'failed' } | { state: 'ready'; info: BodyInfo };

  const full = $derived($appearance.mailWidth === 'full');
  let thread = $state<ThreadDetail | null>(null);
  let expanded = $state<Record<string, boolean>>({});
  let bodies = $state<Record<string, Body>>({});
  let plain = $state<Record<string, boolean>>({});
  let images = $state<Record<string, boolean>>({});
  let quotes = $state<Record<string, boolean>>({});
  /** What the frame of a mail showed first. */
  let texts = $state<Record<string, string>>({});
  /** Whether a mail holds text that its reader does not see; unset is not known. */
  let hides = $state<Record<string, boolean>>({});
  /** Makes the summary of a mail, where the user has to ask for it. */
  let offers = $state<Record<string, (() => void) | null>>({});
  let translated = $state<Record<string, Shown | null>>({});
  /** The subject of the newest translated mail, under the real one. */
  const subject = $derived(
    thread?.messages
      .map((m) => translated[m.msgid]?.subject)
      .filter((s) => s && s !== thread?.subject)
      .at(-1),
  );
  let confirmLink = $state<LinkTarget | null>(null);
  let scroller = $state<HTMLDivElement | null>(null);
  /** The reply box under the last message; `n` reopens it on each button press. */
  let reply = $state<{ mode: 'reply' | 'reply_all' | 'forward'; n: number } | null>(null);

  $effect(() => {
    if (!reply) return;
    untrack(() => onreply(true));
    return () => onreply(false);
  });

  function startReply(mode: 'reply' | 'reply_all' | 'forward') {
    reply = { mode, n: (reply?.n ?? 0) + 1 };
  }
  /** A reply answers the last mail, not a draft under it. */
  const answered = $derived(thread?.messages.filter((m) => !m.draft).at(-1));

  /** The mail a command works on: the newest one that is unfolded. */
  export function current(): Id | null {
    const unfolded = thread?.messages.filter((m) => !m.draft && expanded[m.msgid]).at(-1);
    return (unfolded ?? answered)?.msgid ?? null;
  }

  /** What the list of commands offers for this mail. */
  export function commands(): PaletteItem[] {
    if (!thread) return [];
    const item = (id: string, title: string, run: () => void) => ({ id, title, hint: strings.commands.mail, run });
    const starItem = (m: Message) => {
      const action = m.starred ? 'unstar' : 'star';
      return item(action, strings.actionTips[action], () => void star(m));
    };
    const answers = answered
      ? [
          item('reply', strings.reply, () => startReply('reply')),
          item('reply_all', strings.replyAll, () => startReply('reply_all')),
          item('forward', strings.forward, () => startReply('forward')),
        ]
      : [];
    const id = current();
    const shown = thread.messages.find((m) => m.msgid === id);
    return [
      ...answers,
      ...(shown && stars ? [starItem(shown)] : []),
      ...toolbarActions(scope ?? thread.scope).map((a) => item(a, strings.actionTips[a], () => void act(a))),
    ];
  }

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
  const shownThread = $derived(thrid);

  $effect(() => {
    const id = shownThread;
    seen = new Set();
    thread = null;
    reply = null;
    expanded = {};
    bodies = {};
    plain = {};
    images = {};
    quotes = {};
    translated = {};
    texts = {};
    hides = {};
    offers = {};
    confirmLink = null;
    untrack(() => scroller && (scroller.scrollTop = 0));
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
    const id = thrid;
    const subject = thread.subject || strings.noSubject;
    const done = await performReporting(id, scope ?? thread.scope, action, subject);
    // Another mail may have been opened meanwhile.
    if (done && id === thrid && CLOSING.includes(action)) onclose();
  }

  /** Mail in Spam and Trash gets no star. */
  const stars = $derived((scope ?? thread?.scope) === 'mail');

  async function star(m: Message) {
    const on = !m.starred;
    const subject = thread?.subject || strings.noSubject;
    try {
      await api.star(m.msgid, on);
      m.starred = on;
    } catch {
      reportActionError(on ? 'star' : 'unstar', subject);
    }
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
    await api.allowSender(m.msgid, m.from.address);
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
  <div class="bar" data-tauri-drag-region>
    {#if back}
      <button class="tool" onclick={onclose} title={strings.back} aria-label={strings.back}>
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M15 18l-6-6 6-6" /></svg>
      </button>
    {/if}
    <div class="gap" data-tauri-drag-region></div>
    {#if thread}
      {#each toolbarActions(scope ?? thread.scope) as a (a)}
        <button class="tool" title={strings.actionTips[a]} aria-label={strings.actionTips[a]} onclick={() => act(a)}>
          <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each ACTION_ICONS[a] as d}<path {d} />{/each}</svg>
          <span class="label">{strings.actionTips[a]}</span>
        </button>
      {/each}
      {#if oncommands}
        <button class="tool" title={strings.commands.open} aria-label={strings.commands.title} onclick={oncommands}>
          <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="m6 8 4 4-4 4" /><path d="M13 16h5" /></svg>
        </button>
      {/if}
    {/if}
  </div>
  <div class="scroll" bind:this={scroller}>
    <div class={['page', { full }]}>
      <h1>{thread?.subject || (thread ? strings.noSubject : '')}</h1>
      {#if subject}<p class="subject" dir="auto">{subject}</p>{/if}
      {#if thread}
        {#each thread.messages as m (m.msgid)}
          {const body = $derived(bodies[m.msgid])}
          {#if expanded[m.msgid]}
            <section class="msg">
              <header>
                <Avatar sender={m.from} size={40} />
                <div class="who">
                  <!-- bdi: a bidi control in the name must not reorder the address. -->
                  <div>
                    {#if m.draft}<span class="draft">{strings.draftLabel}</span>{/if}
                    <b><bdi>{senderName(m.from)}</bdi></b>
                  </div>
                  <div class="addr">
                    {#if m.from.address}<bdi>{shownAddress(m.from.address)}</bdi>{/if}
                    {#if m.to.length}<span>{strings.to} {senderNames(m.to.join(', '))}</span>{/if}
                  </div>
                </div>
                <div class="side">
                  <div class="when">
                    <time class="tabular">{formatFullDate(m.date)}</time>
                    {#if stars && !m.draft}
                      {const tip = $derived(strings.actionTips[m.starred ? 'unstar' : 'star'])}
                      <button class={['star', { starred: m.starred }]} title={tip} aria-label={tip} onclick={() => star(m)}>
                        <Icon name="star" />
                      </button>
                    {/if}
                  </div>
                  {#if m.draft}
                    <button class="edit" onclick={() => edit(m)}>{strings.editDraft}</button>
                  {:else if body?.state === 'ready'}
                    <div class="links">
                      {#if offers[m.msgid]}
                        <button class="chip strong" onclick={() => offers[m.msgid]?.()}><Icon name="summary" />{strings.summary.make}</button>
                      {/if}
                      <button class="chip" onclick={() => (plain[m.msgid] = !plain[m.msgid])}>
                        <Icon name={plain[m.msgid] ? 'image' : 'text'} />{plain[m.msgid] ? strings.formatted : strings.plainText}
                      </button>
                    </div>
                  {/if}
                </div>
              </header>
              {#if !body || body.state === 'loading'}
                <p class="note">{strings.loadingBody}</p>
              {:else if body.state === 'failed'}
                <p class="note fail">
                  {strings.bodyFailed}
                  <button onclick={() => load(m.msgid)}>{strings.retry}</button>
                </p>
              {:else}
                {const security = $derived(body.info.security)}
                {#if security}
                  <SecurityBar msgid={m.msgid} {security} onchange={() => load(m.msgid)} />
                {/if}
                {#if !security || security.open}
                  {#if !m.draft && !body.info.spam}
                    <!-- A translation does not send its text: only a kept summary can come then. -->
                    <Summary
                      msgid={m.msgid}
                      sender={m.from.name || m.from.address || ''}
                      source={texts[m.msgid] ?? (translated[m.msgid] ? '' : null)}
                      room={body.info.summaryRoom}
                      onoffer={(make) => (offers[m.msgid] = make)}
                    />
                  {/if}
                  {#if body.info.remoteCount > 0 && !images[m.msgid] && !plain[m.msgid]}
                    <div class="notice">
                      <Icon name="image" />
                      <span>{strings.imagesBlocked(body.info.remoteCount)}</span>
                      <!-- Spam and encrypted mail never load remote content (Rust refuses it too). -->
                      {#if !body.info.spam && !security?.encrypted}
                        <button onclick={() => (images[m.msgid] = true)}>{strings.showImages}</button>
                        {#if m.from.address}
                          <button onclick={() => allow(m)}>{strings.alwaysFor(shownAddress(m.from.address))}</button>
                        {/if}
                      {/if}
                    </div>
                  {/if}
                  {const show = $derived({ plain: !!plain[m.msgid], images: !!images[m.msgid], quotes: !!quotes[m.msgid] })}
                  {const shown = $derived(translated[m.msgid])}
                  {#if !m.draft}
                    <TranslationBar msgid={m.msgid} {show} onshown={(t) => (translated[m.msgid] = t)} />
                  {/if}
                  <!-- Until another version is translated, the last one stays. -->
                  <MessageFrame
                    msgid={m.msgid}
                    {...shown?.show ?? show}
                    lang={shown?.lang}
                    {onlink}
                    onquotes={() => (quotes[m.msgid] = true)}
                    ontext={(t, hidden) => {
                      texts[m.msgid] ??= t;
                      // The plain view does not show what a reply quotes.
                      if (!show.plain) hides[m.msgid] = hidden;
                    }}
                  />
                  {#if body.info.attachments.length}
                    <Attachments msgid={m.msgid} items={body.info.attachments} />
                  {/if}
                {/if}
              {/if}
            </section>
          {:else}
            <button class="collapsed" onclick={() => open(m)}>
              <Avatar sender={m.from} size={28} />
              <b>{#if m.draft}<span class="draft">{strings.draftLabel}</span>{/if}<bdi>{senderName(m.from)}</bdi></b>
              <span class="snip">{m.snippet ?? ''}</span>
              {#if m.starred}<span class="starred" role="img" aria-label={strings.starred}><Icon name="star" /></span>{/if}
              <time class="tabular">{formatListDate(m.date, now)}</time>
            </button>
          {/if}
        {/each}
        {#if reply && answered}
          {#key reply.n}
            <ReplyBox
              msgid={answered.msgid}
              mode={reply.mode}
              check={hides[answered.msgid] !== false}
              onclose={() => (reply = null)}
            />
          {/key}
        {/if}
      {/if}
    </div>
  </div>
  {#if answered && !reply}
    <div class={['answer', { full }]}>
      <button class="main" onclick={() => startReply('reply')}>
        <Icon name="reply" />
        <span><bdi>{strings.replyTo(senderName(answered.from))}</bdi></span>
      </button>
      <button onclick={() => startReply('reply_all')}><Icon name="reply_all" />{strings.replyAll}</button>
      <button onclick={() => startReply('forward')}><Icon name="forward" />{strings.forward}</button>
    </div>
  {/if}
</article>

{#if confirmLink}
  <LinkDialog target={confirmLink} onanswer={answerLink} />
{/if}

<style>
  article {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--bg);
  }
  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 4px;
    height: 52px;
    padding: 0 16px;
    border-bottom: 1px solid var(--line);
    container-type: inline-size;
  }
  .gap {
    flex: 1;
    height: 100%;
  }
  .tool {
    flex: none;
    min-width: 38px;
    height: 34px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    padding: 0 10px;
    font-size: 13px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
  }
  .tool:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .label {
    display: none;
  }
  /* With room for it, each action says its name. */
  @container (min-width: 620px) {
    .label {
      display: inline;
    }
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-user-select: text;
    user-select: text;
  }
  .page {
    max-width: var(--reading-width);
    margin: 0 auto;
    padding: 24px 24px 28px;
  }
  h1 {
    margin: 0 0 18px;
    font-size: 24px;
    line-height: 1.25;
    font-weight: 700;
    letter-spacing: -0.015em;
    overflow-wrap: anywhere;
    text-wrap: balance;
  }
  .msg {
    padding: 2px 0 14px;
  }
  .msg + .msg,
  .collapsed + .msg {
    border-top: 1px solid var(--line);
    padding-top: 16px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 16px;
  }
  .who {
    flex: 1;
  }
  .who b {
    font-weight: 600;
  }
  .addr {
    font-size: 13px;
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  .side {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
  }
  time {
    font-size: 13px;
    color: var(--mute);
    white-space: nowrap;
  }
  .when {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .star {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    margin-right: -6px;
    padding: 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--mute);
  }
  .star:hover {
    background: var(--hover);
  }
  .star.starred {
    color: var(--star);
  }
  .collapsed .starred {
    flex: none;
    display: flex;
  }
  .links {
    display: flex;
    gap: 6px;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 11px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--bg);
    font-size: 13px;
    color: var(--ink2);
  }
  .chip:hover {
    background: var(--hover);
  }
  .chip.strong {
    border-color: transparent;
    background: var(--accbg);
    color: var(--accink);
    font-weight: 600;
  }
  .chip :global(.icon) {
    width: 14px;
    height: 14px;
  }
  .draft {
    margin-right: 6px;
    font-size: 13px;
    font-weight: 600;
    color: var(--warn);
  }
  .edit,
  .fail button {
    border: 1px solid var(--line);
    border-radius: 7px;
    background: var(--bg);
    padding: 3px 11px;
    font-size: 13px;
    color: var(--ink2);
  }
  .edit:hover,
  .fail button:hover {
    background: var(--hover);
  }
  .subject {
    margin: -10px 0 18px;
    font-size: 16px;
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  .msg :global(.notice) {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 8px;
    margin-bottom: 16px;
    padding: 5px 5px 5px 14px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--list);
    font-size: 13px;
    color: var(--ink2);
  }
  .msg :global(.notice > span) {
    flex: 1 1 150px;
  }
  .msg :global(.notice button) {
    max-width: 100%;
    min-height: 30px;
    padding: 3px 10px;
    border: 0;
    border-radius: 7px;
    background: none;
    font-weight: 600;
    color: var(--acc);
    overflow-wrap: anywhere;
    text-align: left;
  }
  .msg :global(.notice button:hover) {
    background: var(--hover);
  }
  .note {
    color: var(--mute);
  }
  .fail {
    display: flex;
    align-items: center;
    gap: 12px;
    color: var(--warn);
  }
  .collapsed {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 6px;
    border: 0;
    border-top: 1px solid var(--line);
    background: transparent;
    text-align: left;
    color: var(--ink2);
  }
  .collapsed:hover {
    background: var(--hover);
  }
  .collapsed b,
  .snip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .collapsed b {
    flex: 0 1 auto;
    max-width: 45%;
    font-weight: 600;
  }
  .snip {
    flex: 1;
    color: var(--mute);
  }
  .answer {
    flex: none;
    width: 100%;
    max-width: var(--reading-width);
    margin: 0 auto;
    display: flex;
    gap: 8px;
    padding: 10px 24px 20px;
  }
  .full {
    max-width: none;
  }
  .answer button {
    flex: none;
    display: flex;
    align-items: center;
    gap: 9px;
    height: 44px;
    padding: 0 18px;
    border: 1px solid var(--line);
    border-radius: 22px;
    background: var(--bg);
    color: var(--ink2);
  }
  .answer button:hover {
    background: var(--hover);
  }
  .answer .main {
    flex: 1;
  }
  .main span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
