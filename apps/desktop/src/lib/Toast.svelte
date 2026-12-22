<script lang="ts">
  import { strings } from './strings';
  import { toastState, undoLatest } from './toast';
</script>

{#if $toastState}
  <div class="toast" role="status">
    <span>{$toastState.text}</span>
    {#if $toastState.token || $toastState.undo}
      <button onclick={undoLatest}>{strings.undo}</button>
    {/if}
  </div>
{/if}

<style>
  .toast {
    position: fixed;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 9px 14px;
    background: var(--ink);
    color: var(--bg);
    border-radius: 8px;
    font-size: 14px;
    z-index: 30;
  }
  button {
    border: 0;
    background: none;
    color: var(--accink);
    font: inherit;
    font-weight: 600;
    padding: 0;
  }
</style>
