<script lang="ts">
  import { onMount } from 'svelte';
  import { ACTION_ICONS } from './actionIcons';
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
  <h1 data-tauri-drag-region>{strings.drafts}</h1>
  {#if error}
    <p class="empty">{error}</p>
  {:else if drafts && drafts.length === 0}
    <p class="empty">{strings.noDrafts}</p>
  {:else if drafts}
    <ul>
      {#each drafts as d (d.id)}
        <li>
          <button class="open" onclick={() => reopen(d)}>
            <span class="line">
              <span class="to">{d.to.join(', ') || strings.newMessage}</span>
              <span class="when tabular">{formatListDate(d.updatedAt, now)}</span>
            </span>
            <span class="subject" data-testid="draft-subject">{d.subject || strings.noSubject}</span>
            <span class="preview">{d.preview}</span>
            {#if d.syncError}
              <span class="state warn">{strings.gmailRefused(d.syncError)}</span>
            {:else if d.local}
              <span class="state">{strings.smime.local}</span>
            {:else if !d.synced}
              <span class="state">{strings.notInGmail}</span>
            {/if}
          </button>
          <button class="discard" aria-label={strings.discardDraft} title={strings.discardDraft} onclick={() => discard(d)}>
            <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each ACTION_ICONS.trash as d}<path {d} />{/each}</svg>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .drafts {
    flex: 1;
    overflow: auto;
    padding: 0 8px 24px;
  }
  h1 {
    margin: 0;
    padding: 8px 12px 10px;
    font-size: 21px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    border-radius: 10px;
  }
  li:hover {
    background: var(--hover);
  }
  .open {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 9px 4px 9px 12px;
    border: 0;
    border-radius: 10px;
    background: none;
    text-align: left;
  }
  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .to {
    flex: 1;
    font-weight: 600;
  }
  .to,
  .subject,
  .preview,
  .state {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .subject {
    font-size: 13.5px;
  }
  .preview {
    font-size: 13px;
    color: var(--mute);
  }
  .state,
  .when {
    font-size: 12px;
    color: var(--mute);
  }
  .state.warn {
    color: var(--warn);
  }
  .discard {
    flex: none;
    width: 36px;
    height: 36px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 8px;
    background: none;
    color: var(--mute);
  }
  .discard:hover {
    background: var(--field);
    color: var(--ink);
  }
  .empty {
    margin: 0;
    padding: 16px 12px;
    color: var(--mute);
  }
</style>
