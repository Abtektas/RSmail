<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { Editor } from '@tiptap/core';
  import { api, onEvent, type AccountNo, type AttachmentRef, type DraftDto, type Id, type Sending } from './api';
  import { accounts, emailOf, openAccounts } from './accounts';
  import AddressInput from './AddressInput.svelte';
  import { DraftSession, losesFormatting, validate } from './compose';
  import { actionError } from './actions';
  import { panels, takesDrop } from './composeStore';
  import { confirm } from './ConfirmDialog.svelte';
  import { createEditor } from './editor';
  import Icon from './Icon.svelte';
  import { formatSize } from './format';
  import { linux } from './platform';
  import { CANCELLED, explain, withCard } from './smime';
  import { strings } from './strings';
  import { showToast } from './toast';

  let {
    draft,
    onClose,
    onSent,
    quote: original = '',
    check = false,
    inline = false,
    unsaved = false,
    onreload,
    caret,
  }: {
    draft: DraftDto;
    onClose: () => void;
    /** Called once the draft is queued, with the outbox id and draft id. */
    onSent?: (sending: Sending, draftId: Id) => void;
    /** The quoted original at the end of `draft.html`: kept out of the editor so its HTML goes out unchanged. */
    quote?: string;
    /** The quote can hold text the user did not see: it is open, with a word on it. */
    check?: boolean;
    /** In the thread (reply box) instead of the bottom-right panel. */
    inline?: boolean;
    /** Save soon even if the user types nothing (e.g. after a reply mode switch). */
    unsaved?: boolean;
    /** Gmail's version replaced the draft and nothing here is unsaved: show `d` instead. */
    onreload?: (d: DraftDto, caret?: number | null) => void;
    /** Where to put the cursor in the text; `null` leaves the focus alone, unset is a panel the user opened. */
    caret?: number | null;
  } = $props();

  // The panel edits its own copy; the session saves it.
  // svelte-ignore state_referenced_locally
  const session = new DraftSession(draft, api.saveDraft, (old) => void (split = tellSplit(old)));
  let d = $state(session.draft);
  // svelte-ignore state_referenced_locally
  let showCc = $state(draft.cc.length > 0 || draft.bcc.length > 0);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let linkOpen = $state(false);
  let linkHref = $state('');
  let root = $state<HTMLDivElement>();
  let editorEl = $state<HTMLDivElement>();
  let editor: Editor | null = null;
  let unlistenDrop: (() => void) | null = null;
  let unlistenDrafts: (() => void) | null = null;
  let closed = false;
  /** Sent, discarded or closed: nothing left to save on destroy. */
  let done = false;
  /** The text of `html`, one line for each block. */
  function blockText(html: string): string {
    const lines = html.replace(/<br>|<\/(?:p|div|blockquote|tr|li|h[1-6])>/g, '$&\n');
    const text = new DOMParser().parseFromString(lines, 'text/html').body.textContent ?? '';
    return text.replace(/\n{3,}/g, '\n\n').trim();
  }

  /** Empty once the user leaves it out. */
  // svelte-ignore state_referenced_locally
  let quote = $state(original);
  /** Unset until the user opens or closes it. */
  let quoteOpen = $state<boolean | null>(null);
  const showQuote = $derived(quoteOpen ?? check);
  // svelte-ignore state_referenced_locally
  const userHtml = quote && draft.html.endsWith(quote) ? draft.html.slice(0, -quote.length) : draft.html;
  // svelte-ignore state_referenced_locally
  const quoteText = blockText(original);

  /** Files being picked, read or stored. Nothing may close, send or replace the panel's text before they are in it. */
  const jobs = new Set<Promise<void>>();
  /** Gmail has a newer version that could not be shown yet. */
  let stale = false;
  let split: Promise<void> = Promise.resolve();

  /** Gone after the first edit of the text: by then it is simplified. */
  // svelte-ignore state_referenced_locally
  let simplifies = $state(losesFormatting(userHtml));

  const problem = $derived(validate(d));
  /** The window can show another account than the one that sends this. */
  const from = $derived(d.from ?? ($accounts.length > 1 ? emailOf($accounts, d.account) : null));
  /** Who can send this instead. An answer belongs to the account that got the mail. */
  const senders = $derived(
    !inline && onreload && d.kind === 'new' && !d.inReplyTo && $openAccounts.some((a) => a.number !== d.account)
      ? $accounts.filter((a) => a.open || a.number === d.account)
      : [],
  );
  /** On its way to another account: nothing may be typed or dropped meanwhile. */
  let moving = $state(false);
  /** Pictures in the text are not listed as files. */
  const files = $derived(d.attachments.filter((a) => !a.contentId));

  function dropQuote() {
    const html = d.html.endsWith(quote) ? d.html.slice(0, -quote.length) : d.html;
    quote = '';
    patch({ html, text: editor?.getText() ?? '' });
    editor?.commands.focus();
  }

  function patch(p: Partial<DraftDto>) {
    session.update(p);
    d = session.draft;
  }

  onMount(() => {
    if (editorEl) {
      // With a quote the text part is left to the core (html2text of the whole body).
      editor = createEditor(
        editorEl,
        userHtml,
        (html, text) => {
          simplifies = false;
          patch({ html: html + quote, text: quote ? '' : text });
        },
        { url: imageUrl, paste: (pasted) => track(addImages(pasted)) },
      );
      if (typeof caret === 'number') editor.commands.focus(Math.min(caret, editor.state.doc.content.size));
      else if (caret === undefined && draft.to.length > 0) editor.commands.focus('start');
    }
    api
      .onFileDrop((paths) => {
        if (!moving && takesDrop(panel)) track(attachPaths(paths));
      })
      .then((un) => (closed ? un() : (unlistenDrop = un)))
      .catch(() => {});
    panels.add(panel);
    onEvent('drafts-changed', () => void reload())
      .then((un) => (closed ? un() : (unlistenDrafts = un)))
      .catch(() => {});
  });

  const focused = () => !!root?.contains(document.activeElement);
  const panel = {
    id: () => session.draft.id,
    focus: () => void editor?.commands.focus(),
    focused,
    /** The text first: a file on its way may take longer than a quit waits. */
    save: () => session.close().then(settle),
    discard: drop,
  };

  async function tellSplit(old: Id) {
    // Not known counts as still there.
    if ((await api.getDraft(old).catch(() => undefined)) === null) markRemoved();
    else showToast(strings.draftSplit, null);
  }

  /** Sent or deleted in Gmail: from here it could go out twice. */
  function markRemoved() {
    session.markRemoved();
    d = session.draft;
  }

  /** Shows what went wrong, also when another panel has taken this one's place. */
  function fail(text: string) {
    error = text;
    if (closed) actionError.set({ text });
  }

  /** Takes over a version from Gmail, unless something here would be lost. Returns whether it did. */
  async function reload(): Promise<boolean> {
    const { id, rev } = session.draft;
    if (!onreload || id === null || done || closed) return false;
    let fresh: DraftDto | null;
    try {
      fresh = await api.getDraft(id);
    } catch {
      stale = true;
      return false;
    }
    if (fresh?.removed && session.draft.id === id) markRemoved();
    if (fresh?.rev === rev || session.draft.id !== id || session.draft.rev !== rev) return false;
    stale = !idle();
    if (stale) return false;
    if (!fresh) {
      // The text stays here; it is saved again only if it is edited or sent.
      session.detach();
      d = session.draft;
      error = null;
      return false;
    }
    done = true;
    onreload(fresh, editor?.view.hasFocus() ? editor.state.selection.from : null);
    return true;
  }

  /** Nothing unsaved or under way, and the user is not in a field, where a reload would take the focus. */
  function idle(): boolean {
    const fields = [...(root?.querySelectorAll<HTMLInputElement>('.fields input') ?? [])];
    const typing = fields.some((i) => i === document.activeElement || (!i.matches('.subject') && i.value !== ''));
    return !done && !closed && !busy && jobs.size === 0 && session.clean && !linkOpen && !typing;
  }

  function retryReload() {
    // After the event, when the focus has moved.
    if (stale) setTimeout(() => void reload());
  }

  function track(work: Promise<void>) {
    const job = work.finally(() => {
      jobs.delete(job);
      retryReload();
    });
    jobs.add(job);
  }

  /** Waits for files on their way, then saves. */
  async function settle(): Promise<void> {
    while (jobs.size > 0) await Promise.allSettled([...jobs]);
    await session.close();
  }

  /** Saves and lets go of the draft, for another panel to go on with it. */
  export async function release(): Promise<DraftDto> {
    await settle();
    await split;
    if (error !== null) {
      // The other panel would not show that a file is missing.
      const e = error;
      error = null;
      throw e;
    }
    done = true;
    return session.draft;
  }

  function imageUrl(contentId: string): string | null {
    const known = session.draft.attachments.some((a) => a.contentId === contentId);
    if (!known || session.draft.id === null) return null;
    return `mail://localhost/draft-cid/${session.draft.id}/${encodeURIComponent(contentId)}`;
  }

  async function addImages(pasted: File[]) {
    for (const file of pasted) {
      try {
        const image = await api.addInlineImage(draft.account, new Uint8Array(await file.arrayBuffer()));
        const src = `cid:${image.contentId}`;
        add([image]);
        // The window loads the picture from the saved draft.
        await session.save();
        d = session.draft;
        if (editor && !closed) {
          editor.chain().focus().setImage({ src }).run();
        } else {
          // Another panel took its place meanwhile: the picture goes to the end of the text.
          const typed = d.html.slice(0, d.html.length - quote.length);
          patch({ html: `${typed}<p><img src="${src}"></p>${quote}` });
        }
      } catch (e) {
        fail(strings.pastedImageFailed(String(e)));
      }
    }
  }

  // svelte-ignore state_referenced_locally
  if (unsaved) session.update({});

  onDestroy(() => {
    // Replaced or unmounted while open: keep what was typed.
    if (!done) void saveAndUpload().catch(() => {});
    closed = true;
    unlistenDrop?.();
    unlistenDrafts?.();
    panels.delete(panel);
    editor?.destroy();
  });

  async function attachPaths(paths: string[]) {
    if (paths.length === 0) return;
    try {
      add(await api.attachFiles(draft.account, paths));
    } catch (e) {
      fail(String(e));
    }
  }

  async function pick() {
    try {
      add(await api.pickAttachments(draft.account));
    } catch (e) {
      fail(String(e));
    }
  }

  function add(refs: AttachmentRef[]) {
    if (refs.length > 0) patch({ attachments: [...d.attachments, ...refs] });
  }

  function removeAttachment(file: AttachmentRef) {
    patch({ attachments: d.attachments.filter((a) => a !== file) });
  }

  async function saveAndUpload() {
    await settle();
    // Only speeds the upload up: the draft is saved either way.
    if (session.draft.id !== null) await api.draftClosed(session.draft.id).catch(() => {});
  }

  function leave() {
    done = true;
    // Replaced meanwhile: `onClose` would close the other panel.
    if (!closed) onClose();
  }

  async function close() {
    if (busy) return;
    busy = true;
    error = null;
    try {
      await saveAndUpload();
      if (failed()) return;
      leave();
    } catch (e) {
      fail(String(e));
      busy = false;
    }
  }

  async function send() {
    if (problem !== null || busy) return;
    busy = true;
    error = null;
    try {
      await settle();
      if (failed()) return;
      await split;
      const again = session.draft.removed;
      if (again) {
        const ok = await confirm({ title: strings.sendRemovedTitle, body: strings.sendRemovedBody, ok: strings.send });
        if (!ok) {
          busy = false;
          return;
        }
      }
      if (session.draft.id === null) await session.save();
      const id = session.draft.id as Id;
      const out = await withCard((key) => api.send(id, session.draft.rev, again, key));
      onSent?.(out, id);
      leave();
    } catch (e) {
      busy = false;
      if (e === CANCELLED) return;
      fail(explain(e));
      // Refused because Gmail has a newer version? Show that one.
      if (await reload()) showToast(strings.draftReloaded, null);
    }
  }

  /** Gives the mail to another account, and shows it again as it is there. */
  async function sendFrom(account: AccountNo) {
    if (busy || account === d.account) return;
    busy = moving = true;
    error = null;
    try {
      await settle();
      if (failed()) return;
      await split;
      // Its row is gone: only the window has the text.
      if (session.draft.id === null && session.draft.removed) await session.save();
      const { id, rev } = session.draft;
      const moved = id === null ? { ...session.draft, account, from: null } : await api.moveDraft(id, rev, account);
      done = true;
      // Replaced meanwhile: the mail is in Drafts.
      if (!closed) onreload?.(moved);
    } catch (e) {
      fail(String(e));
      busy = false;
      // Refused because Gmail has a newer version? Show that one.
      if (await reload()) showToast(strings.draftReloaded, null);
    } finally {
      moving = false;
    }
  }

  /** A file on its way did not make it: stay open, so the user sees why. */
  function failed(): boolean {
    if (error !== null) busy = false;
    return error !== null;
  }

  async function discard() {
    const ok = await confirm({ title: strings.discardTitle, body: strings.discardBody, ok: strings.discard });
    if (ok) await drop();
  }

  async function drop() {
    busy = true;
    try {
      await settle();
      if (session.draft.id !== null) await api.discardDraft(session.draft.id, session.draft.rev);
      leave();
    } catch (e) {
      fail(String(e));
      busy = false;
      // Refused because Gmail has a newer version? Show that one.
      if (await reload()) showToast(strings.draftNotDiscarded, null);
    }
  }

  function applyLink() {
    const chain = editor?.chain().focus().extendMarkRange('link');
    if (linkHref.trim() === '') chain?.unsetLink().run();
    else chain?.setLink({ href: linkHref.trim() }).run();
    linkOpen = false;
    linkHref = '';
  }

  function onkeydown(e: KeyboardEvent) {
    // Escape is "Save and close", unless a menu, field or input method used it.
    if (e.key === 'Escape' && !e.defaultPrevented && !e.isComposing) {
      e.preventDefault();
      // Text that is no address yet is not in the draft: closing would lose it.
      const bad = root?.querySelector<HTMLElement>('input[aria-invalid="true"]');
      if (bad) bad.focus();
      else void close();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      void send();
    }
  }
</script>

<div
  bind:this={root}
  class={['composer', { inline }]}
  role="dialog"
  tabindex="-1"
  inert={moving}
  aria-label={d.subject || strings.newMessage}
  {onkeydown}
  onfocusout={retryReload}
>
  <header>
    <span class="title">{inline ? '' : d.subject || strings.newMessage}</span>
    <button class="icon" aria-label={strings.closeComposer} title={strings.closeComposer} onclick={close}><Icon name="close" /></button>
  </header>

  <div class="fields">
    {#if senders.length}
      <label class="sender">
        {strings.from}
        <select
          value={d.account}
          disabled={busy}
          onchange={(e) => {
            const to = Number(e.currentTarget.value);
            // The old one shows until the mail has moved.
            e.currentTarget.value = String(d.account);
            void sendFrom(to);
          }}
        >
          {#each senders as a (a.number)}
            <option value={a.number}>{a.number === d.account ? (d.from ?? a.email) : a.email}</option>
          {/each}
        </select>
      </label>
    {:else if from}
      <p class="from">{strings.fromAddress(from)}</p>
    {/if}
    <div class="row">
      <div class="grow">
        <!-- svelte-ignore state_referenced_locally -->
        <AddressInput account={draft.account} label="To" value={d.to} onchange={(to) => patch({ to })} autofocus={caret === undefined && draft.to.length === 0} />
      </div>
      {#if !showCc}
        <button class="link" onclick={() => (showCc = true)}>{strings.ccBcc}</button>
      {/if}
    </div>
    {#if showCc}
      <AddressInput account={draft.account} label={strings.cc} value={d.cc} onchange={(cc) => patch({ cc })} />
      <AddressInput account={draft.account} label={strings.bcc} value={d.bcc} onchange={(bcc) => patch({ bcc })} />
    {/if}
    <input
      class="subject"
      hidden={inline}
      placeholder={strings.subject}
      aria-label={strings.subject}
      value={d.subject}
      oninput={(e) => patch({ subject: e.currentTarget.value })}
    />
  </div>

  <div class="toolbar" role="toolbar" aria-label="Formatting">
    <button aria-label={strings.bold} title={strings.bold} onclick={() => editor?.chain().focus().toggleBold().run()}
      ><Icon name="bold" /></button
    >
    <button
      aria-label={strings.italic}
      title={strings.italic}
      onclick={() => editor?.chain().focus().toggleItalic().run()}><Icon name="italic" /></button
    >
    <button
      aria-label={strings.bulletList}
      title={strings.bulletList}
      onclick={() => editor?.chain().focus().toggleBulletList().run()}><Icon name="bullets" /></button
    >
    <button
      aria-label={strings.numberedList}
      title={strings.numberedList}
      onclick={() => editor?.chain().focus().toggleOrderedList().run()}><Icon name="numbers" /></button
    >
    <button aria-label={strings.link} title={strings.link} onclick={() => (linkOpen = !linkOpen)}><Icon name="link" /></button>
    <button
      aria-label={strings.quote}
      title={strings.quote}
      onclick={() => editor?.chain().focus().toggleBlockquote().run()}><Icon name="quote" /></button
    >
    {#if linkOpen}
      <input
        class="href"
        placeholder={strings.linkPlaceholder}
        aria-label={strings.link}
        bind:value={linkHref}
        onkeydown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault();
            applyLink();
          } else if (e.key === 'Escape') {
            e.preventDefault();
            linkOpen = false;
            editor?.commands.focus();
          }
        }}
      />
    {/if}
  </div>

  {#if d.encrypt}
    <p class="notice">{strings.smime.encryptNote}</p>
  {/if}
  {#if d.removed}
    <p class="notice">{strings.draftRemoved}</p>
  {/if}
  {#if simplifies}
    <p class="notice">{strings.simplifies}</p>
  {/if}
  <div class="body" bind:this={editorEl}></div>

  {#if quote}
    {#if check}
      <p class="notice">{strings.checkQuote}</p>
    {/if}
    <div class="quote-acts">
      <button class="link" onclick={() => (quoteOpen = !showQuote)}
        >{showQuote ? strings.hideQuote : strings.showQuote}</button
      >
      {#if showQuote}
        <button class="link" onclick={dropQuote}>{strings.dropQuote}</button>
      {/if}
    </div>
    {#if showQuote}
      <div class="quote">{quoteText}</div>
    {/if}
  {/if}

  {#if files.length > 0}
    <ul class="files">
      {#each files as a, i (a.blob + i)}
        <li>
          <span class="name">{a.name}</span>
          <span class="size">{formatSize(a.size)}</span>
          <button
            class="icon"
            aria-label={strings.removeAttachment(a.name)}
            onclick={() => removeAttachment(a)}><Icon name="close" /></button
          >
        </li>
      {/each}
    </ul>
  {/if}

  <footer>
    <button class="send" disabled={problem !== null || busy} onclick={send}><Icon name="send" />{strings.send}</button>
    <button class="icon" aria-label={strings.attach} title={strings.attach} onclick={() => track(pick())}><Icon name="attach" /></button>
    {#if linux || d.sign || d.encrypt}
      <button
        class="icon"
        aria-label={strings.smime.sign}
        title={strings.smime.sign}
        aria-pressed={d.sign}
        onclick={() => patch({ sign: !d.sign })}><Icon name="seal" /></button
      >
      <button
        class="icon"
        aria-label={strings.smime.encrypt}
        title={strings.smime.encrypt}
        aria-pressed={d.encrypt}
        onclick={() => patch({ encrypt: !d.encrypt })}><Icon name="lock" /></button
      >
    {/if}
    <span class={['msg', { warn: error !== null }]}>{error ?? problem ?? ''}</span>
    <button class="icon" aria-label={strings.discardDraft} title={strings.discardDraft} onclick={discard}><Icon name="trash" /></button>
  </footer>
</div>

<style>
  .composer {
    position: fixed;
    right: 24px;
    bottom: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    width: min(560px, calc(100vw - 48px));
    height: min(520px, calc(100vh - 60px));
    background: var(--bg);
    color: var(--ink);
    border: 1px solid var(--line);
    border-bottom: 0;
    border-radius: 10px 10px 0 0;
    box-shadow: 0 8px 30px rgba(0, 0, 0, 0.18);
  }
  .composer.inline {
    position: static;
    width: auto;
    height: auto;
    min-height: 260px;
    margin: 12px 0;
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: none;
  }
  .composer.inline header {
    padding: 2px 8px;
    background: none;
  }
  .composer.inline .body {
    min-height: 120px;
  }
  footer .icon[aria-pressed='true'] {
    background: var(--accbg);
    color: var(--accink);
  }
  .quote-acts {
    display: flex;
    gap: 12px;
    margin: 4px 12px 0;
  }
  .quote {
    max-height: 160px;
    overflow: auto;
    margin: 4px 12px;
    padding-left: 1ex;
    border-left: 1px solid var(--line);
    color: var(--ink2);
    font-size: 13px;
    white-space: pre-wrap;
  }
  header {
    display: flex;
    align-items: center;
    padding: 8px 12px;
    background: var(--side);
    border-radius: 10px 10px 0 0;
  }
  .title {
    flex: 1;
    font-size: 14px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fields {
    padding: 0 12px;
  }
  .row {
    display: flex;
    align-items: center;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .subject {
    width: 100%;
    padding: 8px 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    outline: none;
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: 14px;
  }
  .toolbar {
    display: flex;
    gap: 2px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--line);
  }
  .toolbar button,
  .icon {
    display: grid;
    place-items: center;
    min-width: 32px;
    height: 30px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--ink2);
    font: inherit;
    font-size: 14px;
    padding: 2px 6px;
  }
  .toolbar button:hover,
  .icon:hover {
    background: var(--hover);
  }
  .href {
    flex: 1;
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 2px 6px;
    font: inherit;
    font-size: 13px;
  }
  .body {
    flex: 1;
    overflow: auto;
    padding: 8px 12px;
    font-size: 14px;
    line-height: 1.5;
  }
  .body :global(.editor-body) {
    min-height: 100%;
    outline: none;
  }
  .body :global(img) {
    max-width: 100%;
    height: auto;
  }
  .from {
    margin: 0;
    padding: 6px 0 0;
    color: var(--ink2);
    font-size: 13px;
  }
  .sender {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 0 0;
    color: var(--ink2);
    font-size: 13px;
  }
  .sender select {
    min-width: 0;
    max-width: 100%;
    height: 28px;
    padding: 0 6px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--bg);
    color: var(--ink);
    font: inherit;
  }
  .notice {
    margin: 0;
    padding: 6px 12px;
    background: var(--card);
    color: var(--ink2);
    font-size: 12px;
  }
  .body :global(blockquote) {
    margin: 0 0 0 0.8ex;
    border-left: 1px solid var(--line);
    padding-left: 1ex;
    color: var(--ink2);
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 6px 12px;
    list-style: none;
  }
  .files li {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 4px 2px 8px;
    border-radius: 6px;
    background: var(--card);
    font-size: 13px;
  }
  .size {
    color: var(--mute);
  }
  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border-top: 1px solid var(--line);
  }
  .files .icon {
    min-width: 24px;
    height: 22px;
    padding: 0;
  }
  .files :global(svg) {
    width: 12px;
    height: 12px;
  }
  .send {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    border: 0;
    border-radius: 18px;
    padding: 0 18px;
    background: var(--acc);
    color: var(--onacc);
    font: inherit;
    font-weight: 600;
  }
  .send:disabled {
    opacity: 0.45;
  }
  .msg {
    flex: 1;
    color: var(--mute);
    font-size: 12px;
  }
  .msg.warn {
    color: var(--warn);
  }
  .link {
    border: 0;
    background: none;
    color: var(--mute);
    font: inherit;
    font-size: 13px;
  }
  button:focus-visible,
  input:focus-visible {
    outline: 2px solid var(--acc);
    outline-offset: 1px;
  }
</style>
