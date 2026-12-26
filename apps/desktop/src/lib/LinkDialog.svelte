<script lang="ts">
  import type { LinkTarget } from './linkTarget';
  import { strings } from './strings';

  let { target, onanswer }: { target: LinkTarget; onanswer: (ok: boolean) => void } = $props();

  let openButton = $state<HTMLButtonElement>();

  function focusCancel(node: HTMLButtonElement) {
    node.focus();
  }

  // Same key rules as ConfirmDialog: no view behind sees a key, and Enter
  // anywhere but on Open means Cancel.
  $effect(() => {
    const onkey = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === 'Escape' || (e.key === 'Enter' && e.target !== openButton)) {
        e.preventDefault();
        onanswer(false);
      }
    };
    window.addEventListener('keydown', onkey, true);
    return () => window.removeEventListener('keydown', onkey, true);
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={() => onanswer(false)}>
  <div
    class="dialog"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="link-title"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
  >
    <h2 id="link-title">{strings.linkTitle}</h2>
    <p class="label">{target.kind === 'web' ? strings.linkSite : strings.linkRecipients}</p>
    <p class="host" dir="ltr">{target.host}</p>
    <p class="label">{strings.linkAddress}</p>
    <p class="url" dir="ltr">{target.shown}</p>
    <div class="row">
      <button {@attach focusCancel} onclick={() => onanswer(false)}>{strings.cancel}</button>
      <!-- The second click of a double click on the mail link must not open it. -->
      <button bind:this={openButton} onclick={(e) => e.detail <= 1 && onanswer(true)}>{strings.openLink}</button>
    </div>
  </div>
</div>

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
    width: min(480px, calc(100vw - 40px));
    max-height: calc(100vh - 40px);
    overflow-y: auto;
    padding: 18px 20px;
    background: var(--bg);
    color: var(--ink);
    border: 1px solid var(--line);
    border-radius: 10px;
    /* Wrap, never truncate: the end of a host is the part that matters. */
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  h2 {
    margin: 0 0 12px;
    font-size: 16px;
  }
  .label {
    margin: 0 0 2px;
    color: var(--mute);
    font-size: 12px;
  }
  .host {
    margin: 0 0 12px;
    font-size: 16px;
    font-weight: 600;
  }
  .url {
    margin: 0 0 16px;
    max-height: 30vh;
    overflow-y: auto;
    color: var(--ink2);
    font-size: 13px;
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
</style>
