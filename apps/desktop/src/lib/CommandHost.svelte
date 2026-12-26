<script lang="ts" module>
  import { writable } from 'svelte/store';
  import { api, type CommandOutput, type Id, type UserCommand } from './api';
  import { showToast } from './toast';
  import { strings as text } from './strings';

  type Run = { title: string; output: CommandOutput | null; error: string | null };

  const current = writable<Run | null>(null);
  let busy = false;

  /** Runs one of the user's commands on a mail. Rust asks for consent when it is new. */
  export async function runCommand(command: UserCommand, msgid: Id) {
    if (busy) return showToast(text.commands.busy, null);
    busy = true;
    const { title } = command;
    current.set({ title, output: null, error: null });
    try {
      const output = await api.runUserCommand(msgid, command.id);
      const silent = output?.ok && !output.text.trim() && !output.errorText.trim();
      if (silent) showToast(text.commands.done(title), null);
      current.set(output && !silent ? { title, output, error: null } : null);
    } catch (e) {
      current.set(String(e) === 'cancelled' ? null : { title, output: null, error: String(e) });
    } finally {
      busy = false;
    }
  }
</script>

<script lang="ts">
  import { strings } from './strings';

  const running = $derived($current !== null && !$current.output && $current.error === null);

  function close() {
    // It closes by itself when the program has ended.
    if (running) void api.cancelUserCommand().catch(() => {});
    else current.set(null);
  }

  function modal(node: HTMLDialogElement) {
    node.showModal();
    return () => node.close();
  }

  $effect(() => {
    if (!$current) return;
    const stop = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key !== 'Escape') return;
      e.preventDefault();
      close();
    };
    window.addEventListener('keydown', stop, true);
    return () => window.removeEventListener('keydown', stop, true);
  });
</script>

{#if $current}
  <dialog {@attach modal} aria-labelledby="command-title" oncancel={(e) => e.preventDefault()}>
    <h2 id="command-title"><bdi>{$current.title}</bdi></h2>
    <div role="status">
      {#if running}
        <p>{strings.commands.running}</p>
      {:else if $current.error !== null}
        <p class="warn">{strings.commands.failed($current.error)}</p>
      {:else if $current.output}
        {const out = $derived($current.output)}
        {#if !out.ok}<p class="warn">{strings.commands.endedWithError}</p>{/if}
        <!-- Text of a program that read a stranger's mail: never HTML. -->
        {#if out.text.trim()}<pre>{out.text}</pre>{/if}
        {#if out.errorText.trim()}<pre class="warn">{out.errorText}</pre>{/if}
      {/if}
    </div>
    <div class="row"><button onclick={close}>{running ? strings.cancel : strings.commands.close}</button></div>
  </dialog>
{/if}

<style>
  dialog {
    width: min(620px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
    margin: auto;
    padding: 18px 20px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--bg);
    color: var(--ink);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  h2 {
    margin: 0 0 10px;
    font-size: 16px;
  }
  p {
    margin: 0 0 12px;
    color: var(--ink2);
  }
  pre {
    max-height: 50vh;
    margin: 0 0 12px;
    padding: 12px;
    overflow: auto;
    border-radius: 8px;
    background: var(--card);
    font: 13px/1.5 ui-monospace, 'SF Mono', Menlo, monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  .warn {
    color: var(--warn);
  }
  .row {
    display: flex;
    justify-content: flex-end;
  }
  button {
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--bg);
    padding: 4px 12px;
  }
</style>
