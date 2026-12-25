<script lang="ts">
  import { openAccounts } from '../accounts';
  import { strings } from '../strings';
  import Pick from './Pick.svelte';
  import Senders from './Senders.svelte';
  import type { PageProps } from './Settings.svelte';

  let { settings, change, run }: PageProps = $props();

  const text = strings.prefs;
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

{#if !settings.alwaysShowImages}
  {#each $openAccounts as account (account.number)}
    <Senders {account} several={$openAccounts.length > 1} {run} />
  {/each}
{/if}
