<script lang="ts">
  import { onMount } from 'svelte';
  import { api, onEvent, type Account, type AccountNo, type SyncProblem, type SyncStatus } from '../api';
  import { accounts, openAccounts, removeAccount, signingIn } from '../accounts';
  import { strings } from '../strings';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { run }: PageProps = $props();

  const text = strings.accounts;
  /** Being removed: on a large mailbox it takes a while. */
  let removing = $state<AccountNo | null>(null);

  /** Why an account does not sync now. */
  let problems = $state<Record<AccountNo, SyncProblem | null>>({});

  onMount(() => {
    const off = onEvent<SyncStatus>('sync-status', (h) => (problems[h.account] = h.problem)).catch(() => null);
    return () => void off.then((off) => off?.());
  });
  // Again after each sign-in, which reads the accounts anew.
  $effect(() => {
    for (const { number } of $openAccounts) {
      api.health(number).then(
        (h) => (problems[number] = h.problem),
        () => {},
      );
    }
  });

  const signedOut = (account: Account) => !account.open || problems[account.number]?.kind === 'signed_out';
  function note(account: Account): string | undefined {
    if (removing === account.number) return text.removing;
    if (signedOut(account)) return text.notOpen;
    return problems[account.number]?.kind === 'keychain' ? strings.keychainStatus : undefined;
  }

  async function remove(account: Account) {
    if (removing !== null) return;
    await run(() => removeAccount(account, () => (removing = account.number)));
    removing = null;
  }
</script>

{#each $accounts as account (account.number)}
  <Row name={account.email} note={note(account)}>
    {#if signedOut(account)}
      <button class="plain" aria-label="{strings.signInAgain}: {account.email}" disabled={removing !== null} onclick={() => signingIn.set({ again: account })}>{strings.signInAgain}</button>
    {/if}
    <button class="plain" disabled={removing !== null} aria-label="{text.remove}: {account.email}" onclick={() => remove(account)}
      >{text.remove}</button
    >
  </Row>
{/each}
<Row name={text.another} note={text.anotherNote}>
  <button class="plain" onclick={() => signingIn.set({ again: null })}>{text.add}</button>
</Row>
