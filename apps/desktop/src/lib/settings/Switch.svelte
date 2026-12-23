<script lang="ts">
  import Row from './Row.svelte';

  /** A setting that is on or off. */
  let {
    id,
    name,
    note,
    on,
    disabled = false,
    onswitch,
  }: {
    id: string;
    name: string;
    note?: string;
    on: boolean;
    disabled?: boolean;
    onswitch: (on: boolean) => void;
  } = $props();
</script>

<Row {id} {name} {note}>
  <button role="switch" aria-checked={on} aria-labelledby={id} {disabled} onclick={() => onswitch(!on)}>
    <span></span>
  </button>
</Row>

<style>
  button {
    width: 42px;
    height: 25px;
    padding: 3px;
    border: 0;
    border-radius: 13px;
    background: var(--mute);
  }
  button[aria-checked='true'] {
    background: var(--acc);
  }
  button:focus-visible {
    outline-offset: 2px;
  }
  button:disabled {
    opacity: 0.4;
  }
  span {
    display: block;
    width: 19px;
    height: 19px;
    border-radius: 50%;
    background: var(--bg);
    transition: transform 0.12s;
  }
  button[aria-checked='true'] span {
    transform: translateX(17px);
  }
  @media (prefers-reduced-motion: reduce) {
    span {
      transition: none;
    }
  }
</style>
