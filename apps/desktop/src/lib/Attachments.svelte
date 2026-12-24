<script lang="ts">
  import { api, type Attachment } from './api';
  import { formatSize, isExecutable } from './format';
  import { strings } from './strings';

  let { msgid, items }: { msgid: string; items: Attachment[] } = $props();
  const THUMB_MAX = 8 * 1024 * 1024;
  let warn = $state<Attachment | null>(null);
  let note = $state<string | null>(null);

  function open(a: Attachment) {
    if (isExecutable(a.name)) warn = a;
    else api.openAttachment(msgid, a.idx).catch((e) => (note = String(e)));
  }

  async function save(a: Attachment) {
    try {
      const p = await api.saveAttachment(msgid, a.idx);
      if (p) note = strings.saved(p);
    } catch (e) {
      note = String(e);
    }
  }
</script>

<div class="atts">
  {#each items as a (a.idx)}
    <div class="att">
      {#if a.mime.startsWith('image/') && a.size < THUMB_MAX}
        <button class="thumb" onclick={() => open(a)} aria-label={`${strings.open} ${a.name}`}>
          <img src={`mail://localhost/att/${msgid}/${a.idx}`} alt="" loading="lazy" />
        </button>
      {/if}
      <div class="meta">
        <span class="name" title={a.name}>{a.name}</span>
        <span class="size tabular">{formatSize(a.size)}</span>
      </div>
      <div class="acts">
        <button onclick={() => open(a)}>{strings.open}</button>
        <button onclick={() => save(a)}>{strings.save}</button>
      </div>
    </div>
  {/each}
</div>
{#if note}<p class="note">{note}</p>{/if}

{#if warn}
  <div class="scrim" role="presentation" onclick={() => (warn = null)}>
    <div class="dialog" role="alertdialog" aria-modal="true" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
      <h2>{strings.executableTitle}</h2>
      <p>{strings.executableBody(warn.name)}</p>
      <div class="actions">
        <button onclick={() => (warn = null)}>{strings.cancel}</button>
        <button
          class="danger"
          onclick={() => {
            api.openAttachment(msgid, warn!.idx).catch((e) => (note = String(e)));
            warn = null;
          }}>{strings.openAnyway}</button
        >
      </div>
    </div>
  </div>
{/if}

<style>
  .atts {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    margin: 12px 0 4px;
  }
  .att {
    width: 220px;
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .thumb {
    border: 0;
    padding: 0;
    background: var(--card);
    border-radius: 6px;
    overflow: hidden;
    height: 110px;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .meta {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font-size: 13px;
  }
  /* Never cut: the end of the name says what the file is. */
  .name {
    overflow-wrap: anywhere;
    min-width: 0;
    color: var(--ink);
  }
  .size {
    color: var(--mute);
    flex: none;
  }
  .acts {
    display: flex;
    gap: 6px;
  }
  .acts button,
  .actions button {
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    padding: 2px 10px;
    font-size: 13px;
    color: var(--ink2);
  }
  .acts button:hover {
    background: var(--hover);
  }
  .note {
    font-size: 13px;
    color: var(--mute);
    overflow-wrap: anywhere;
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
