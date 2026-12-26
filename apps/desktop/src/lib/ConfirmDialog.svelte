<script lang="ts" module>
  import { writable } from 'svelte/store';
  import { strings as text } from './strings';

  export interface Question {
    title: string;
    body: string;
    /** Label of the destructive button. */
    ok: string;
  }

  const pending = writable<{ q: Question; resolve: (ok: boolean) => void } | null>(null);
  let resolveOpen: ((ok: boolean) => void) | null = null;

  /** Ask before something that cannot be undone. Resolves `true` only on `ok`. */
  export function confirm(q: Question): Promise<boolean> {
    resolveOpen?.(false); // a newer question replaces the old one
    return new Promise((resolve) => {
      resolveOpen = resolve;
      pending.set({ q, resolve });
    });
  }

  /** Ask before deleting forever. */
  export function confirmDelete(): Promise<boolean> {
    return confirm({ title: text.deleteForeverTitle, body: text.deleteForeverBody, ok: text.delete });
  }
</script>

<script lang="ts">
  import { strings } from './strings';

  function answer(ok: boolean) {
    $pending?.resolve(ok);
    pending.set(null);
  }

  function focusCancel(node: HTMLButtonElement) {
    node.focus();
  }

  let deleteButton = $state<HTMLButtonElement>();

  // While open, keys belong to the dialog: handle them first on `window`,
  // mark Esc/Enter handled and stop every key from reaching the views behind.
  // Enter anywhere but on Delete means Cancel.
  $effect(() => {
    if (!$pending) return;
    const onkey = (e: KeyboardEvent) => {
      // No handler behind the modal sees any key; default actions still run.
      e.stopPropagation();
      if (e.key === 'Tab') {
        // Keep the focus on the dialog's buttons, not on the views behind.
        e.preventDefault();
        const buttons = [...(deleteButton?.parentElement?.querySelectorAll('button') ?? [])];
        const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const next = e.shiftKey ? (at <= 0 ? buttons.length - 1 : at - 1) : (at + 1) % buttons.length;
        buttons[next]?.focus();
      } else if (e.key === 'Escape' || (e.key === 'Enter' && e.target !== deleteButton)) {
        e.preventDefault();
        answer(false);
      }
    };
    window.addEventListener('keydown', onkey, true);
    return () => window.removeEventListener('keydown', onkey, true);
  });
</script>

{#if $pending}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="scrim" onclick={() => answer(false)}>
    <div
      class="dialog"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="confirm-title"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <h2 id="confirm-title">{$pending.q.title}</h2>
      <p>{$pending.q.body}</p>
      <div class="row">
        <button {@attach focusCancel} onclick={() => answer(false)}>{strings.cancel}</button>
        <button class="danger" bind:this={deleteButton} onclick={() => answer(true)}>{$pending.q.ok}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.35);
    z-index: 40;
  }
  .dialog {
    width: 320px;
    padding: 18px 20px;
    background: var(--bg);
    color: var(--ink);
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  h2 {
    margin: 0 0 6px;
    font-size: 16px;
  }
  p {
    margin: 0 0 16px;
    color: var(--ink2);
    font-size: 14px;
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  button {
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    color: var(--ink);
    padding: 4px 12px;
    font: inherit;
  }
  button:focus-visible {
    outline: 2px solid var(--acc);
    outline-offset: 1px;
  }
  .danger {
    color: var(--warn);
  }
</style>
