<script lang="ts">
  import { untrack } from 'svelte';
  import { api, type TranslationSettings } from '../api';
  import { languageName, TARGETS } from '../languages';
  import { strings } from '../strings';
  import Pick from './Pick.svelte';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';

  let { settings, mac, change, run }: PageProps = $props();

  const text = strings.prefs.translation;
  const saved = $derived(settings.translation);
  let installed = $state<string[] | null>(null);
  let asked = 0;

  /** What macOS has now, for the language in use. */
  async function look() {
    const mine = ++asked;
    const found = await api.installedLanguages(TARGETS).catch(() => null);
    if (found && mine === asked) installed = found;
  }
  // By value: another rule changes `saved` too. The change is saved by then:
  // the shell handles the calls in order.
  const target = $derived(saved.target ?? mac.language);
  $effect(() => {
    void target;
    untrack(() => void look());
  });

  const free = $derived(TARGETS.filter((code) => code !== target && !saved.languages[code]));
  const names = (codes: string[]) => codes.map(languageName).join(', ');

  const set = (part: Partial<TranslationSettings>) => change({ translation: { ...saved, ...part } });
  const rule = (code: string, choice: 'always' | 'never') => set({ languages: { ...saved.languages, [code]: choice } });

  function forget(code: string) {
    const { [code]: _, ...languages } = saved.languages;
    void set({ languages });
  }
</script>

<!-- Back from System Settings, there may be more languages. -->
<svelte:window onfocus={look} />

<Row id="set-target" name={text.target} note={text.targetNote}>
  <select aria-labelledby="set-target" value={saved.target ?? ''} onchange={(e) => set({ target: e.currentTarget.value || null })}>
    <option value="">{text.system(languageName(mac.language))}</option>
    {#each TARGETS as code (code)}<option value={code}>{languageName(code)}</option>{/each}
  </select>
</Row>
<Pick
  id="set-others"
  name={text.others}
  value={saved.others ?? 'ask'}
  options={[
    ['ask', strings.prefs.ask],
    ['always', strings.prefs.always],
    ['never', strings.prefs.never],
  ]}
  onpick={(others) => set({ others: others === 'ask' ? null : others })}
/>
<Row name={text.installed} note={installed ? names(installed) || text.noneInstalled : text.checking}>
  <button class="plain" onclick={() => run(api.openLanguageSettings)}>{strings.prefs.systemSettings}</button>
</Row>

<h2>{text.exceptions}</h2>
{#each Object.entries(saved.languages) as [code, choice] (code)}
  <Row id="set-rule-{code}" name={languageName(code)}>
    <select
      aria-labelledby="set-rule-{code}"
      value={choice}
      onchange={(e) => {
        const to = e.currentTarget.value;
        if (to === 'always' || to === 'never') void rule(code, to);
        else forget(code);
      }}
    >
      <option value="always">{strings.prefs.always}</option>
      <option value="never">{strings.prefs.never}</option>
      <option value="">{strings.prefs.remove}</option>
    </select>
  </Row>
{/each}
<Row id="set-add" name={text.add}>
  <select
    aria-labelledby="set-add"
    value=""
    onchange={(e) => {
      const code = e.currentTarget.value;
      e.currentTarget.value = '';
      if (code) void rule(code, 'never');
    }}
  >
    <option value="">{text.choose}</option>
    {#each free as code (code)}<option value={code}>{languageName(code)}</option>{/each}
  </select>
</Row>
