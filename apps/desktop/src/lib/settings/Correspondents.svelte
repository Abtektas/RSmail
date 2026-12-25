<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Account, type Correspondent } from '../api';
  import { explain } from '../smime';
  import { strings } from '../strings';
  import Row from './Row.svelte';

  /** Whom mail of one account can be encrypted to. */
  let { account, several }: { account: Account; several: boolean } = $props();

  const text = strings.smime;
  let all = $state<Correspondent[]>([]);
  let error = $state<string | null>(null);

  async function run(change?: () => Promise<unknown>) {
    try {
      await change?.();
      all = await api.correspondents(account.number);
      error = null;
    } catch (e) {
      error = explain(e);
    }
  }
  onMount(() => void run());

  const day = (at: number) => new Date(at * 1000).toLocaleDateString();
</script>

<h2>{several ? text.peopleOf(account.email) : text.people}</h2>
<Row name={text.addCertificate} note={error ?? text.peopleNote}>
  <button class="plain" onclick={() => run(() => api.addCertificate(account.number))}>{text.choose}</button>
</Row>
{#each all as c (c.email)}
  <Row name={c.email} note="{c.name}. {text.issued(c.issuer, day(c.until))}">
    <button
      class="plain"
      aria-label="{strings.prefs.remove}: {c.email}"
      onclick={() => run(() => api.forgetCorrespondent(account.number, c.email))}>{strings.prefs.remove}</button
    >
  </Row>
{/each}
