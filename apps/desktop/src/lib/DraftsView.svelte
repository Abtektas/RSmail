<script lang="ts">
  import { onMount } from 'svelte';
  import { actionError } from './actions';
  import { api, onEvent, type DraftSummary } from './api';
  import { composer, openSaved, panelOf } from './composeStore';
  import { confirm } from './ConfirmDialog.svelte';
  import { formatListDate } from './format';
  import { strings } from './strings';
  import { today } from './today';

  let drafts = $state<DraftSummary[] | null>(null);
  let error = $state<string | null>(null);
  const now = $derived(new Date($today));

  async function load() {
    try {
      drafts = await api.listDrafts();
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    const offs = (['outbox-changed', 'drafts-changed', 'sent', 'send-failed'] as const).map((n) =>
      onEvent(n, () => void load()).catch(() => null),
    );
    // A panel closing (saved, sent or discarded) changes the list.
    let first = true;
    const unsub = composer.subscribe(() => {
      if (!first) void load();
      first = false;
    });
    return () => {
      unsub();
      offs.forEach((p) => p.then((f) => f?.()));
    };
  });

  async function reopen(d: DraftSummary) {
    const full = await api.getDraft(d.id).catch(() => null);
    if (full) openSaved(full);
  }

  async function discard(d: DraftSummary) {
    // An open panel has to go too, or it would save the draft again. The one
    // open now: Gmail's version could replace it while the question is open.
    const open = panelOf(d.id);
    const ok = await confirm({ title: strings.discardTitle, body: strings.discardBody, ok: strings.discard });
    if (!ok) return;
    if (open) await open.discard();
    else await api.discardDraft(d.id, d.rev).catch((e) => actionError.set({ text: String(e) }));
    await load();
  }
</script>

<div class="drafts">
  {#if error}
    <p class="empty">{error}</p>
  {:else if drafts && drafts.length === 0}
    <p class="empty">{strings.noDrafts}</p>
  {:else if drafts}
    <ul>
      {#each drafts as d (d.id)}
        <li>
          <button class="row" onclick={() => reopen(d)}>
            <span class="to">{d.to.join(', ') || strings.newMessage}</span>
            <span class="text">
              <span class="subject" data-testid="draft-subject">{d.subject || strings.noSubject}</span>
              <span class="preview">{d.preview}</span>
            </span>
            {#if d.syncError}
              <span class="state warn">{strings.gmailRefused(d.syncError)}</span>
            {:else if !d.synced}
              <span class="state">{strings.notInGmail}</span>
            {/if}
            <span class="when tabular">{formatListDate(d.updatedAt, now)}</span>
          </button>
          <button class="icon" aria-label={strings.discardDraft} title={strings.discardDraft} onclick={() => discard(d)}
            >🗑</button
          >
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .drafts {
    flex: 1;
    overflow: auto;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    border-bottom: 1px solid var(--line);
  }
  li:hover {
    background: var(--hover);
  }
  .row {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 12px;
    padding: 9px 12px;
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: 14px;
    text-align: left;
  }
  .to {
    flex: 0 0 180px;
  }
  .text {
    flex: 1;
  }
  .state {
    color: var(--mute);
    font-size: 12px;
    max-width: 40%;
  }
  .state.warn {
    color: var(--warn);
  }
  .state,
  .to,
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .preview {
    color: var(--mute);
    margin-left: 6px;
  }
  .when {
    color: var(--mute);
    font-size: 12px;
  }
  .icon {
    border: 0;
    background: none;
    padding: 4px 10px;
    color: var(--mute);
  }
  .empty {
    padding: 24px;
    color: var(--mute);
  }
</style>
