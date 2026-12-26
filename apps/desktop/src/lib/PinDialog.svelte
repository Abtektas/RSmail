<script lang="ts" module>
  import { writable } from 'svelte/store';

  interface Question {
    /** The PIN is typed at the card reader. */
    pad: boolean;
    /** What was wrong with the last one. */
    problem: string | null;
  }

  const pending = writable<{ q: Question; resolve: (pin: string | null) => void } | null>(null);
  let resolveOpen: ((pin: string | null) => void) | null = null;

  /** Asks for the PIN of the smart card. `null`: the user cancelled. Empty with `pad`: they are ready to type it there. */
  export function askPin(q: Question): Promise<string | null> {
    resolveOpen?.(null); // a newer question replaces the old one
    return new Promise((resolve) => {
      resolveOpen = resolve;
      pending.set({ q, resolve });
    });
  }
</script>

<script lang="ts">
  import { strings } from './strings';

  const text = strings.smime;
  let pin = $state('');
  let dialog = $state<HTMLDivElement>();

  function answer(value: string | null) {
    const question = $pending;
    // Not kept here a moment longer.
    pin = '';
    pending.set(null);
    question?.resolve(value);
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if ($pending?.q.pad) answer('');
    else if (pin) answer(pin);
  }

  function focus(node: HTMLElement) {
    node.focus();
  }

  // Same key rules as ConfirmDialog: no view behind sees a key.
  $effect(() => {
    if (!$pending) return;
    const onkey = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === 'Escape') {
        e.preventDefault();
        answer(null);
      } else if (e.key === 'Tab') {
        e.preventDefault();
        const all = [...(dialog?.querySelectorAll<HTMLElement>('input, button') ?? [])];
        const at = all.indexOf(document.activeElement as HTMLElement);
        all[(at + (e.shiftKey ? all.length - 1 : 1)) % all.length]?.focus();
      }
    };
    window.addEventListener('keydown', onkey, true);
    return () => window.removeEventListener('keydown', onkey, true);
  });
</script>

{#if $pending}
  <div class="scrim">
    <div bind:this={dialog} class="dialog" role="dialog" aria-modal="true" aria-labelledby="pin-title" tabindex="-1">
      <form onsubmit={submit}>
        <h2 id="pin-title">{text.pinTitle}</h2>
        {#if $pending.q.problem}<p class="warn" role="alert">{$pending.q.problem}</p>{/if}
        {#if $pending.q.pad}
          <p>{text.pinPad}</p>
        {:else}
          <label>
            {text.pin}
            <input type="password" autocomplete="off" spellcheck="false" bind:value={pin} {@attach focus} />
          </label>
          <p>{text.pinNote}</p>
        {/if}
        <div class="row">
          <button type="button" onclick={() => answer(null)}>{strings.cancel}</button>
          {#if $pending.q.pad}
            <button class="ok" {@attach focus}>{text.ready}</button>
          {:else}
            <button class="ok" aria-disabled={!pin}>{text.unlock}</button>
          {/if}
        </div>
      </form>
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
    margin: 0 0 10px;
    font-size: 16px;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
    color: var(--ink2);
  }
  input {
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 8px 10px;
    background: var(--field);
    color: var(--ink);
    font: inherit;
    font-size: 14px;
  }
  input:focus-visible,
  button:focus-visible {
    outline: 2px solid var(--acc);
    outline-offset: 1px;
  }
  p {
    margin: 8px 0 16px;
    font-size: 13px;
    color: var(--mute);
  }
  .warn {
    margin: 0 0 10px;
    color: var(--warn);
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
  .ok {
    border-color: transparent;
    background: var(--acc);
    color: var(--onacc);
  }
  .ok[aria-disabled='true'] {
    opacity: 0.6;
  }
</style>
