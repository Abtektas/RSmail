<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { Editor } from '@tiptap/core';
  import { api, type AttachmentRef, type DraftDto, type Id } from './api';
  import AddressInput from './AddressInput.svelte';
  import { DraftSession, validate } from './compose';
  import { confirm } from './ConfirmDialog.svelte';
  import { createEditor } from './editor';
  import { formatSize } from './format';
  import { strings } from './strings';

  let {
    draft,
    onClose,
    onSent,
    quote = '',
    inline = false,
    unsaved = false,
    onchange,
  }: {
    draft: DraftDto;
    onClose: () => void;
    /** Called once the draft is queued, with the outbox id and draft id. */
    onSent?: (outboxId: Id, draftId: Id) => void;
    /** The quoted original at the end of `draft.html`: kept out of the editor so its HTML goes out unchanged. */
    quote?: string;
    /** In the thread (reply box) instead of the bottom-right panel. */
    inline?: boolean;
    /** Save soon even if the user types nothing (e.g. after a reply mode switch). */
    unsaved?: boolean;
    onchange?: (d: DraftDto) => void;
  } = $props();

  // The panel edits its own copy; the session saves it.
  // svelte-ignore state_referenced_locally
  const session = new DraftSession(draft, api.saveDraft);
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
  let closed = false;
  /** Sent, discarded or closed: nothing left to save on destroy. */
  let done = false;
  let showQuote = $state(false);
  // svelte-ignore state_referenced_locally
  const userHtml = quote && draft.html.endsWith(quote) ? draft.html.slice(0, -quote.length) : draft.html;
  // svelte-ignore state_referenced_locally
  const quoteText = quote
    ? (new DOMParser().parseFromString(quote, 'text/html').body.textContent ?? '')
    : '';

  const problem = $derived(validate(d));

  function patch(p: Partial<DraftDto>) {
    session.update(p);
    d = session.draft;
    onchange?.(d);
  }

  onMount(() => {
    if (editorEl) {
      // With a quote the text part is left to the core (html2text of the whole body).
      editor = createEditor(editorEl, userHtml, (html, text) =>
        patch({ html: html + quote, text: quote ? '' : text }),
      );
      if (draft.to.length > 0) editor.commands.focus('start');
    }
    api
      .onFileDrop((paths) => void attachPaths(paths))
      .then((un) => (closed ? un() : (unlistenDrop = un)))
      .catch(() => {});
  });

  // svelte-ignore state_referenced_locally
  if (unsaved) session.update({});

  onDestroy(() => {
    // Replaced or unmounted while open: keep what was typed.
    if (!done) void session.close().catch(() => {});
    closed = true;
    unlistenDrop?.();
    editor?.destroy();
  });

  async function attachPaths(paths: string[]) {
    if (paths.length === 0) return;
    try {
      add(await api.attachFiles(paths));
    } catch (e) {
      error = String(e);
    }
  }

  async function pick() {
    try {
      add(await api.pickAttachments());
    } catch (e) {
      error = String(e);
    }
  }

  function add(refs: AttachmentRef[]) {
    if (refs.length > 0) patch({ attachments: [...d.attachments, ...refs] });
  }

  function removeAttachment(i: number) {
    patch({ attachments: d.attachments.filter((_, j) => j !== i) });
  }

  async function close() {
    if (busy) return;
    busy = true;
    try {
      await session.close();
      done = true;
      onClose();
    } catch (e) {
      error = String(e);
      busy = false;
    }
  }

  async function send() {
    if (problem !== null || busy) return;
    busy = true;
    error = null;
    try {
      await session.close();
      if (session.draft.id === null) await session.save();
      const id = session.draft.id as Id;
      const out = await api.send(id, session.draft.rev);
      done = true;
      onSent?.(out, id);
      onClose();
    } catch (e) {
      error = String(e);
      busy = false;
    }
  }

  async function discard() {
    const ok = await confirm({ title: strings.discardTitle, body: strings.discardBody, ok: strings.discard });
    if (!ok) return;
    busy = true;
    try {
      await session.close();
      if (session.draft.id !== null) await api.discardDraft(session.draft.id);
      done = true;
      onClose();
    } catch (e) {
      error = String(e);
      busy = false;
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
  class="composer"
  class:inline
  role="dialog"
  tabindex="-1"
  aria-label={d.subject || strings.newMessage}
  {onkeydown}
>
  <header>
    <span class="title">{inline ? '' : d.subject || strings.newMessage}</span>
    <button class="icon" aria-label={strings.closeComposer} title={strings.closeComposer} onclick={close}>×</button>
  </header>

  <div class="fields">
    <div class="row">
      <div class="grow">
        <!-- svelte-ignore state_referenced_locally -->
        <AddressInput label="To" value={d.to} onchange={(to) => patch({ to })} autofocus={draft.to.length === 0} />
      </div>
      {#if !showCc}
        <button class="link" onclick={() => (showCc = true)}>{strings.ccBcc}</button>
      {/if}
    </div>
    {#if showCc}
      <AddressInput label={strings.cc} value={d.cc} onchange={(cc) => patch({ cc })} />
      <AddressInput label={strings.bcc} value={d.bcc} onchange={(bcc) => patch({ bcc })} />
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
      ><b>B</b></button
    >
    <button
      aria-label={strings.italic}
      title={strings.italic}
      onclick={() => editor?.chain().focus().toggleItalic().run()}><i>I</i></button
    >
    <button
      aria-label={strings.bulletList}
      title={strings.bulletList}
      onclick={() => editor?.chain().focus().toggleBulletList().run()}>•</button
    >
    <button
      aria-label={strings.numberedList}
      title={strings.numberedList}
      onclick={() => editor?.chain().focus().toggleOrderedList().run()}>1.</button
    >
    <button aria-label={strings.link} title={strings.link} onclick={() => (linkOpen = !linkOpen)}>🔗</button>
    <button
      aria-label={strings.quote}
      title={strings.quote}
      onclick={() => editor?.chain().focus().toggleBlockquote().run()}>❝</button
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

  <div class="body" bind:this={editorEl}></div>

  {#if quote}
    <button class="link quote-toggle" onclick={() => (showQuote = !showQuote)}
      >{showQuote ? strings.hideQuote : strings.showQuote}</button
    >
    {#if showQuote}
      <div class="quote">{quoteText}</div>
    {/if}
  {/if}

  {#if d.attachments.length > 0}
    <ul class="files">
      {#each d.attachments as a, i (a.blob + i)}
        <li>
          <span class="name">{a.name}</span>
          <span class="size">{formatSize(a.size)}</span>
          <button
            class="icon"
            aria-label={strings.removeAttachment(a.name)}
            onclick={() => removeAttachment(i)}>×</button
          >
        </li>
      {/each}
    </ul>
  {/if}

  <footer>
    <button class="send" disabled={problem !== null || busy} onclick={send}>{strings.send}</button>
    <button class="icon" aria-label={strings.attach} title={strings.attach} onclick={pick}>📎</button>
    <span class="msg" class:warn={error !== null}>{error ?? problem ?? ''}</span>
    <button class="icon" aria-label={strings.discardDraft} title={strings.discardDraft} onclick={discard}>🗑</button>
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
  .quote-toggle {
    align-self: flex-start;
    margin: 0 12px;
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
    min-width: 28px;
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
  .send {
    border: 0;
    border-radius: 16px;
    padding: 6px 18px;
    background: var(--acc);
    color: #fff;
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
