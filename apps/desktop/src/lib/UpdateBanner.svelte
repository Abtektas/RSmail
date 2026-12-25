<script lang="ts">
  import { onMount } from 'svelte';
  import { actionError } from './actions';
  import { onEvent } from './api';
  import Banner from './Banner.svelte';
  import { strings } from './strings';
  import { later, lookDaily, newVersion, update, updating } from './updates';

  const text = strings.update;

  onMount(() => {
    const stop = lookDaily();
    const off = onEvent<number>('update-progress', (percent) => updating.update((u) => u && { percent })).catch(() => null);
    return () => {
      stop();
      void off.then((off) => off?.());
    };
  });
</script>

{#if $updating}
  <Banner calm>{text.busy($updating.percent)}</Banner>
{:else if $newVersion && $newVersion.version !== $later}
  {@const found = $newVersion}
  <Banner calm>
    {text.found(found.version)}
    <button onclick={() => update(found).catch((e) => actionError.set({ text: String(e) }))}>
      {found.installs ? text.install : text.download}
    </button>
    <button onclick={() => later.set(found.version)}>{text.later}</button>
  </Banner>
{/if}
