<script lang="ts">
  import { onMount } from 'svelte';
  import { api, onEvent, shownAccount, type AccountNo, type Diagnostics, type OfAccount, type SyncEvent, type SyncProblem } from './api';
  import { openAccounts, signingIn } from './accounts';
  import { formatFullDate } from './format';
  import { span } from './healthStatus';
  import { strings } from './strings';

  const text = strings.diag;

  /** Starts with the one whose mail the window shows. */
  let account = $state<AccountNo>(shownAccount());
  let data = $state<Diagnostics | null>(null);
  let loadError = $state<string | null>(null);
  /** Why the last button did nothing; stays when a load succeeds. */
  let buttonError = $state<string | null>(null);
  /** From a click on "Sync now" until the next word from sync. */
  let syncing = $state(false);
  let now = $state(Date.now() / 1000);

  let loading = false;
  let again = false;

  /** One request at a time: a burst of events ends in one more, not in many. */
  async function load() {
    if (loading) {
      again = true;
      return;
    }
    loading = true;
    do {
      again = false;
      const of = account;
      try {
        const read = await api.diagnostics(of);
        // The user may have chosen another account meanwhile.
        if (of === account) [data, loadError] = [read, null];
      } catch (e) {
        if (of === account) loadError = String(e);
      }
      now = Date.now() / 1000;
    } while (again);
    loading = false;
  }

  function choose(number: AccountNo) {
    account = number;
    data = null;
    loadError = buttonError = null;
    syncing = false;
    void load();
  }

  onMount(() => {
    void load();
    const offs = [
      onEvent<OfAccount>('sync-status', (h) => {
        if (h.account === account) syncing = false;
        void load();
      }),
      ...(['sync-busy', 'threads-changed', 'op-failed', 'outbox-changed', 'sent', 'send-failed'] as const).map((n) =>
        onEvent(n, () => void load()),
      ),
    ].map((p) => p.catch(() => null));
    const tick = setInterval(() => (now = Date.now() / 1000), 30_000);
    return () => {
      clearInterval(tick);
      offs.forEach((p) => p.then((off) => off?.()));
    };
  });

  /** Whether the command worked. */
  async function run(command: () => Promise<void>): Promise<boolean> {
    try {
      await command();
      buttonError = null;
      return true;
    } catch (e) {
      buttonError = String(e);
      return false;
    }
  }

  async function syncNow() {
    syncing = true;
    if (!(await run(() => api.syncNow(account)))) syncing = false;
  }

  function connection(d: Diagnostics): string {
    if (d.health.syncBusy) return text.otherProcess;
    if (d.health.problem) return text.notConnected;
    return d.health.connected ? text.connected : text.connecting;
  }

  function problemText(p: SyncProblem): string {
    if (p.kind === 'signed_out') return text.signedOut;
    return p.kind === 'keychain' ? text.keychain(p.detail) : p.detail;
  }

  function eventText(e: SyncEvent): string {
    const what = e.problem
      ? problemText(e.problem)
      : e.pendingBodies
        ? text.syncedLeft(e.pendingBodies)
        : text.synced;
    return e.warning ? `${what} (${e.warning})` : what;
  }
</script>

<!-- Back from System Settings, the permission may have changed. -->
<svelte:window onfocus={() => void load()} />

<div class="diagnostics">
  <h1>{strings.diagnostics}</h1>
  {#if $openAccounts.length > 1}
    <label class="account">
      {strings.account}
      <select value={account} onchange={(e) => choose(Number(e.currentTarget.value))}>
        {#each $openAccounts as a (a.number)}<option value={a.number}>{a.email}</option>{/each}
      </select>
    </label>
  {/if}
  {#each [loadError, buttonError] as error}
    {#if error}<p class="warn" role="alert">{error}</p>{/if}
  {/each}
  <div class="buttons">
    <button disabled={syncing || !data || data.health.syncBusy} onclick={syncNow}
      >{syncing ? text.syncing : text.syncNow}</button
    >
    <button onclick={() => run(api.showLogFile)}>{text.showLog}</button>
  </div>

  {#if data}
    <dl>
      <dt>{text.connection}</dt>
      <dd>{connection(data)}</dd>
      <dt>{text.lastSync}</dt>
      <dd>
        {#if data.health.lastSuccessAt === null}
          {text.never}
        {:else}
          {formatFullDate(data.health.lastSuccessAt)} ({text.ago(span(data.health.lastSuccessAt, now))})
        {/if}
      </dd>
      <dt>{text.problem}</dt>
      <dd class={{ warn: !!data.health.problem }}>
        {data.health.problem ? problemText(data.health.problem) : text.none}
        {#if data.health.problem?.kind === 'signed_out'}
          {const again = $derived($openAccounts.find((a) => a.number === account))}
          {#if again}<button onclick={() => signingIn.set({ again })}>{strings.signInAgain}</button>{/if}
        {/if}
      </dd>
      <dt>{text.pendingBodies}</dt>
      <dd class="tabular">{data.health.pendingBodies}</dd>
      <dt>{text.notifications}</dt>
      <dd class={{ warn: data.notifications === 'denied' }}>
        {text.permission[data.notifications]}
        {#if data.notifications === 'denied'}
          <button onclick={() => run(api.openNotificationSettings)}>{text.openSettings}</button>
        {/if}
      </dd>
      <dt>{text.version}</dt>
      <dd>{data.version}</dd>
    </dl>

    <h2>{text.actions}</h2>
    {#if data.actions.length}
      <div class="wide"><table>
        <thead>
          <tr>
            <th>{text.action}</th>
            <th>{text.state}</th>
            <th>{text.age}</th>
            <th>{text.failedAttempts}</th>
            <th>{text.error}</th>
          </tr>
        </thead>
        <tbody>
          {#each data.actions as a}
            <tr>
              <td>{text.kinds[a.kind] ?? a.kind}</td>
              <td class={{ warn: a.failed }}>{a.failed ? text.failed : text.pending}</td>
              <td class="tabular" title={formatFullDate(a.createdAt)}>{span(a.createdAt, now) ?? '< 1 min'}</td>
              <td class="tabular">{a.attempts}</td>
              <td class="long">{a.error ?? ''}</td>
            </tr>
          {/each}
        </tbody>
      </table></div>
    {:else}
      <p class="quiet">{text.noActions}</p>
    {/if}

    <h2>{text.history}</h2>
    <p class="quiet">{data.history.length ? text.historyNote : text.noHistory}</p>
    {#if data.history.length}
      <ol>
        {#each data.history as e}
          <li>
            <span class="when tabular">{formatFullDate(e.at)}</span>
            <span class={['long', { warn: !!e.problem }]}>{eventText(e)}</span>
          </li>
        {/each}
      </ol>
    {/if}
  {/if}
</div>

<style>
  .diagnostics {
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    padding: 20px 24px 40px;
  }
  h1 {
    margin: 0 0 14px;
    font-size: 24px;
    letter-spacing: -0.015em;
  }
  h2 {
    margin: 26px 0 6px;
    font-size: 15px;
  }
  .account {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 14px;
    color: var(--mute);
    font-size: 13px;
  }
  .account select {
    min-width: 0;
    height: 28px;
    padding: 0 6px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--bg);
    color: var(--ink);
    font: inherit;
  }
  .buttons {
    display: flex;
    gap: 8px;
  }
  button {
    padding: 4px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--card);
    color: var(--ink);
    font-size: 13px;
  }
  button:hover:not(:disabled) {
    background: var(--hover);
  }
  button:disabled {
    color: var(--mute);
  }
  dl {
    display: grid;
    grid-template-columns: 170px minmax(0, 1fr);
    align-items: baseline;
    gap: 6px 14px;
    margin: 18px 0 0;
  }
  dt {
    color: var(--mute);
  }
  dd {
    margin: 0;
  }
  /* The user may want to copy an error into a report. */
  dd,
  .long,
  [role='alert'] {
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  dd button {
    margin-left: 8px;
  }
  .warn {
    color: var(--warn);
  }
  .quiet {
    margin: 0;
    color: var(--mute);
  }
  .wide {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    color: var(--mute);
    font-weight: 400;
    text-align: left;
    white-space: nowrap;
  }
  th,
  td {
    padding: 5px 14px 5px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
  }
  td:not(.long) {
    white-space: nowrap;
  }
  ol {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    gap: 14px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }
  .when {
    flex: 0 0 156px;
    color: var(--mute);
  }
</style>
