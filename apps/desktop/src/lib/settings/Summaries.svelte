<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type SummaryModel, type SummarySettings } from '../api';
  import { languageName } from '../languages';
  import { strings } from '../strings';
  import Pick from './Pick.svelte';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { settings, mac, change, run }: PageProps = $props();

  const text = strings.prefs.summary;
  let model = $state<SummaryModel | null>(null);

  const look = () =>
    void api.summaryModel().then(
      (m) => (model = m),
      () => {},
    );
  onMount(look);

  const when = $derived(!settings.summaries ? 'off' : settings.summary.onRequest ? 'ask' : 'auto');
  const mine = $derived(languageName(settings.translation.target ?? mac.language));
  const set = (part: Partial<SummarySettings>) => change({ summary: { ...settings.summary, ...part } });
</script>

<!-- Back from System Settings, the model may be there. -->
<svelte:window onfocus={look} />

<Row name={text.model} note={text.modelNote}>
  {#if model}<span class={{ ready: model === 'ready' }}>{text.states[model]}</span>{/if}
  {#if model === 'off'}
    <button class="plain" onclick={() => run(api.openModelSettings)}>{strings.prefs.systemSettings}</button>
  {/if}
</Row>
<Pick
  id="set-when"
  name={text.when}
  note={text.whenNote}
  value={when}
  options={[
    ['auto', text.auto],
    ['ask', text.onRequest],
    ['off', text.off],
  ]}
  onpick={(to) =>
    change({ summaries: to !== 'off', ...(to !== 'off' && { summary: { ...settings.summary, onRequest: to === 'ask' } }) })}
/>
{#if settings.summaries}
  <Pick
    id="set-length"
    name={text.length}
    value={settings.summary.length}
    options={[
      ['short', text.lengths.short],
      ['normal', text.lengths.normal],
      ['long', text.lengths.long],
    ]}
    onpick={(length) => set({ length })}
  />
  <Pick
    id="set-language"
    name={text.language}
    note={settings.summary.translate ? text.languageNote : undefined}
    value={settings.summary.translate ? 'mine' : 'mail'}
    options={[
      ['mail', text.ofMail],
      ['mine', mine],
    ]}
    onpick={(language) => set({ translate: language === 'mine' })}
  />
  <Pick
    id="set-mails"
    name={text.mails}
    note={text.mailsNote}
    value={settings.summary.mails}
    options={[
      ['most', '300'],
      ['longer', '800'],
      ['longest', '2,000'],
    ]}
    onpick={(mails) => set({ mails })}
  />
{/if}

<style>
  span {
    color: var(--mute);
  }
  .ready {
    color: var(--ink);
  }
</style>
