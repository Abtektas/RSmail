<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Kept, type Storage } from '../api';
  import { custom, loadCustom } from '../custom';
  import { formatSize } from '../format';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { run }: PageProps = $props();

  const text = strings.prefs.storage;
  let storage = $state<Storage | null>(null);

  const load = async () => void (storage = await api.storage());
  onMount(() => {
    void loadCustom();
    void run(load);
  });

  const clear = (what: Kept) =>
    run(async () => {
      await api.clearKept(what);
      await load();
    });
</script>

{#snippet kept(what: Kept, name: string, amount: string, empty: boolean)}
  <Row {name} note={amount}>
    <button class="plain" disabled={empty} aria-label="{strings.delete}: {name}" onclick={() => clear(what)}>{strings.delete}</button>
  </Row>
{/snippet}

<h2>{text.title}</h2>
<p>{text.note}</p>
<Row name={text.mailbox} note={storage ? text.mails(storage.messages, formatSize(storage.mailBytes)) : text.counting}>
  <button class="plain" onclick={() => run(api.showDataFolder)}>{text.folder}</button>
</Row>
{#if storage}
  <!-- Images of older versions have no known size. -->
  {@render kept('images', text.images, formatSize(storage.imageBytes), false)}
  {@render kept('summaries', text.summaries, text.ofMails(storage.summaries), !storage.summaries)}
  {@render kept('translations', text.translations, text.ofMails(storage.translations), !storage.translations)}
{/if}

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
