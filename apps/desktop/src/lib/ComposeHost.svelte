<script lang="ts">
  import Composer from './Composer.svelte';
  import { closeComposer, composer, openComposer, showSendToast } from './composeStore';
</script>

{#if $composer}
  {#key $composer.n}
    <Composer
      draft={$composer.draft}
      quote={$composer.quote}
      caret={$composer.caret}
      onClose={closeComposer}
      onSent={showSendToast}
      onreload={openComposer}
    />
  {/key}
{/if}
