<script lang="ts">
  import Composer from './Composer.svelte';
  import { closeComposer, composer, showSendToast } from './composeStore';
</script>

{#if $composer}
  {#key $composer.n}
    <Composer draft={$composer.draft} quote={$composer.quote} onClose={closeComposer} onSent={showSendToast} />
  {/key}
{/if}
