<script lang="ts">
  import type { Account, AccountNo } from '../api';
  import { accounts, removeAccount, signingIn } from '../accounts';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { run }: PageProps = $props();

  const text = strings.accounts;
  /** Being removed: on a large mailbox it takes a while. */
  let removing = $state<AccountNo | null>(null);

  async function remove(account: Account) {
    if (removing !== null) return;
    await run(() => removeAccount(account, () => (removing = account.number)));
    removing = null;
  }
</script>

{#each $accounts as account (account.number)}
  <Row name={account.email} note={removing === account.number ? text.removing : account.open ? undefined : text.notOpen}>
    {#if !account.open}
      <button class="plain" disabled={removing !== null} onclick={() => signingIn.set({ again: account })}>{strings.signInAgain}</button>
    {/if}
    <button class="plain" disabled={removing !== null} aria-label="{text.remove}: {account.email}" onclick={() => remove(account)}
      >{text.remove}</button
    >
  </Row>
{/each}
<Row name={text.another} note={text.anotherNote}>
  <button class="plain" onclick={() => signingIn.set({ again: null })}>{text.add}</button>
</Row>
