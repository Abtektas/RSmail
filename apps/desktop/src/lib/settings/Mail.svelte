<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../api';
  import { strings } from '../strings';
  import Pick from './Pick.svelte';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { settings, change, run }: PageProps = $props();

  const text = strings.prefs;
  let senders = $state<string[]>([]);

  const load = async () => void (senders = await api.allowedSenders());
  onMount(() => void run(load));

  const forget = (sender: string) =>
    run(async () => {
      await api.forgetSender(sender);
      await load();
    });
</script>

<Pick
  id="set-images"
  name={text.images}
  note={text.imagesNote}
  value={settings.alwaysShowImages ? 'always' : 'ask'}
  options={[
    ['ask', text.ask],
    ['always', text.always],
  ]}
  onpick={(images) => change({ alwaysShowImages: images === 'always' })}
/>
<Pick
  id="set-undo"
  name={text.undo}
  note={text.undoNote}
  value={settings.undoSendSecs}
  options={[5, 10, 20, 30].map((n) => [n, text.seconds(n)])}
  onpick={(undoSendSecs) => change({ undoSendSecs })}
/>

{#if senders.length && !settings.alwaysShowImages}
  <h2>{text.senders}</h2>
  {#each senders as sender (sender)}
    <Row name={sender}>
      <button class="plain" aria-label="{text.remove}: {sender}" onclick={() => forget(sender)}>{text.remove}</button>
    </Row>
  {/each}
{/if}
