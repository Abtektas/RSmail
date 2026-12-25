<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Account } from '../api';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  /** The senders whose images always load in one account. */
  let { account, several, run }: { account: Account; several: boolean; run: PageProps['run'] } = $props();

  const text = strings.prefs;
  let senders = $state<string[]>([]);

  const load = async () => void (senders = await api.allowedSenders(account.number));
  onMount(() => void run(load));

  const forget = (sender: string) =>
    run(async () => {
      await api.forgetSender(account.number, sender);
      await load();
    });
</script>

{#if senders.length}
  <h2>{several ? text.sendersOf(account.email) : text.senders}</h2>
  {#each senders as sender (sender)}
    <Row name={sender}>
      <button
        class="plain"
        aria-label="{text.remove}: {sender}{several ? `, ${account.email}` : ''}"
        onclick={() => forget(sender)}>{text.remove}</button
      >
    </Row>
  {/each}
{/if}
