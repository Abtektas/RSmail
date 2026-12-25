<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import { api, type Account, type Kept, type Storage } from '../api';
  import { formatSize } from '../format';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  /** What one account keeps on this Mac. `children`: beside the size of the mailbox. */
  let { account, several, run, children }: { account: Account; several: boolean; run: PageProps['run']; children?: Snippet } =
    $props();

  const text = strings.prefs.storage;
  let storage = $state<Storage | null>(null);

  const load = async () => void (storage = await api.storage(account.number));
  onMount(() => void run(load));

  const clear = (what: Kept) =>
    run(async () => {
      await api.clearKept(account.number, what);
      await load();
    });
</script>

{#snippet kept(what: Kept, name: string, amount: string, empty: boolean)}
  <Row {name} note={amount}>
    <button
      class="plain"
      disabled={empty}
      aria-label="{strings.delete}: {name}{several ? `, ${account.email}` : ''}"
      onclick={() => clear(what)}>{strings.delete}</button
    >
  </Row>
{/snippet}

{#if several}<h3>{account.email}</h3>{/if}
<Row name={text.mailbox} note={storage ? text.mails(storage.messages, formatSize(storage.mailBytes)) : text.counting}>{@render children?.()}</Row>
{#if storage}
  <!-- Images of older versions have no known size. -->
  {@render kept('images', text.images, formatSize(storage.imageBytes), false)}
  {@render kept('summaries', text.summaries, text.ofMails(storage.summaries), !storage.summaries)}
  {@render kept('translations', text.translations, text.ofMails(storage.translations), !storage.translations)}
{/if}

<style>
  h3 {
    margin: 18px 0 0;
    font-size: 13px;
    overflow-wrap: anywhere;
  }
</style>
