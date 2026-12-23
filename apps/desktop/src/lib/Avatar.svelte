<script lang="ts">
  import type { Sender } from './api';
  import { initials, tint } from './avatar';
  import { senderName } from './format';

  let { sender, size = 36 }: { sender: Sender | undefined; size?: number } = $props();
  const name = $derived(sender ? senderName(sender) : '');
</script>

<span
  aria-hidden="true"
  style:width="{size}px"
  style:height="{size}px"
  style:font-size="{size * 0.36}px"
  style:background={tint(sender?.address ?? name)}>{initials(name)}</span
>

<style>
  span {
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: #17202b;
    font-weight: 650;
  }
</style>
