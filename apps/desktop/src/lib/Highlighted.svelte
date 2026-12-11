<script lang="ts">
  import type { Segment } from './api';

  let { segments }: { segments: Segment[] } = $props();
</script>

<!-- Text nodes only: mail text never becomes markup. -->
{#each segments as s, i (i)}{#if s.hit}<mark>{s.text}</mark>{:else}{s.text}{/if}{/each}
