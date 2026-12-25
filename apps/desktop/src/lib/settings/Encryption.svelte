<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type CardLibrary, type OwnCertificate } from '../api';
  import { openAccounts } from '../accounts';
  import { explain } from '../smime';
  import { strings } from '../strings';
  import Correspondents from './Correspondents.svelte';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { run }: PageProps = $props();

  const text = strings.smime;
  let library = $state<CardLibrary | null>(null);
  let own = $state<OwnCertificate[] | null>(null);
  let problem = $state<string | null>(null);
  let reading = $state(false);

  async function load() {
    library = await api.cardLibrary();
    own = null;
    problem = null;
  }
  onMount(() => void run(load));

  async function read() {
    reading = true;
    problem = null;
    try {
      own = await api.cardCertificates();
    } catch (e) {
      own = null;
      problem = explain(e);
    } finally {
      reading = false;
    }
  }

  const day = (at: number) => new Date(at * 1000).toLocaleDateString();
  const uses = (c: OwnCertificate) =>
    [c.signs && text.forSigning, c.encrypts && text.forEncryption].filter(Boolean).join(', ') || text.forNothing;
</script>

<Row name={text.library} note={library?.path ?? text.noLibrary}>
  {#if library?.chosen}
    <button class="plain" onclick={() => run(() => api.resetCardLibrary().then(load))}>{text.useOpensc}</button>
  {/if}
  <button class="plain" onclick={() => run(async () => void ((await api.chooseCardLibrary()) && (await load())))}
    >{text.choose}</button
  >
</Row>
<Row name={text.cardName} note={problem ?? text.cardNote}>
  <button class="plain" disabled={reading || !library?.path} onclick={read}>{reading ? text.reading : text.readCard}</button>
</Row>
{#if own}
  {#if !own.length}<Row name={text.emptyCard} />{/if}
  {#each own as c, i (i)}
    <Row name={c.emails.join(', ') || c.name} note="{uses(c)}. {text.issued(c.issuer, day(c.until))}" />
  {/each}
{/if}

{#each $openAccounts as account (account.number)}
  <Correspondents {account} several={$openAccounts.length > 1} />
{/each}
