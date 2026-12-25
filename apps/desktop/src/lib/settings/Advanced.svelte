<script lang="ts">
  import { onMount } from 'svelte';
  import { openAccounts } from '../accounts';
  import { api } from '../api';
  import { custom, loadCustom } from '../custom';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';
  import Storage from './Storage.svelte';

  let { run }: PageProps = $props();

  const text = strings.prefs.storage;
  const several = $derived($openAccounts.length > 1);
  onMount(() => void loadCustom());
</script>

{#snippet folder()}
  <button class="plain" onclick={() => run(api.showDataFolder)}>{text.folder}</button>
{/snippet}

<h2>{text.title}</h2>
<p>{text.note}</p>
{#each $openAccounts as account (account.number)}
  <Storage {account} {several} {run}>{#if !several}{@render folder()}{/if}</Storage>
{/each}
{#if several}<Row name={text.all}>{@render folder()}</Row>{/if}

<h2>{strings.customise.title}</h2>
<Row name={strings.customise.count($custom.commands.length)} note={strings.customise.note}>
  <button class="plain" onclick={() => run(() => api.openLink(strings.customise.url))}>{strings.customise.help}</button>
  <button class="plain" onclick={() => run(api.showCustomFolder)}>{strings.customise.folder}</button>
</Row>
{#each $custom.problems as problem}<p class="problem">{problem}</p>{/each}

<style>
  p {
    margin: 0;
    color: var(--mute);
    font-size: 13px;
  }
  .problem {
    margin-top: 10px;
    color: var(--warn);
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
</style>
