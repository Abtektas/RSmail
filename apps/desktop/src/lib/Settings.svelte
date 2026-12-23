<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Appearance, type TranslationSettings } from './api';
  import { custom, loadCustom } from './custom';
  import { languageName, TARGETS } from './languages';
  import { appearance } from './appearance';
  import { strings } from './strings';

  let { email }: { email: string } = $props();

  const text = strings.look;
  let error = $state<string | null>(null);

  let translation = $state<TranslationSettings | null>(null);
  let system = $state('en');
  let summaries = $state<{ on: boolean; ready: boolean } | null>(null);

  onMount(() => {
    void loadCustom();
    api.summarySettings().then(
      ([on, ready]) => (summaries = { on, ready }),
      () => {},
    );
    api.translationSettings().then(
      ([saved, language]) => ([translation, system] = [saved, language]),
      () => {},
    );
  });

  async function translate(change: Partial<TranslationSettings>) {
    if (!translation) return;
    translation = { ...translation, ...change };
    try {
      await api.setTranslationSettings(translation);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  async function summarize(on: boolean) {
    if (summaries) summaries.on = on;
    try {
      await api.setSummaries(on);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  function askAgain(language: string) {
    const { [language]: _, ...languages } = translation?.languages ?? {};
    void translate({ languages });
  }

  async function choose(change: Partial<Appearance>) {
    const next = { ...$appearance, ...change };
    appearance.set(next);
    try {
      await api.setAppearance(next);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#snippet choice(key: keyof Appearance, label: string, note: string, options: Record<string, string>)}
  <div class="set">
    <div class="about">
      <div class="name" id="set-{key}">{label}</div>
      <div class="note">{note}</div>
    </div>
    <div class="options" role="group" aria-labelledby="set-{key}">
      {#each Object.entries(options) as [value, name] (value)}
        <button aria-pressed={$appearance[key] === value} onclick={() => choose({ [key]: value })}>{name}</button>
      {/each}
    </div>
  </div>
{/snippet}

<div class="settings">
  <h1>{strings.settings}</h1>
  <p class="note">{strings.signedInAs(email)}</p>
  {#if error}<p class="warn" role="alert">{error}</p>{/if}
  <h2>{text.title}</h2>
  {@render choice('theme', text.theme, text.themeNote, text.themes)}
  {@render choice('density', text.density, text.densityNote, text.densities)}
  {@render choice('textSize', text.textSize, text.textSizeNote, text.textSizes)}

  {#if summaries}
    {@const words = strings.summary}
    <h2>{words.title}</h2>
    <div class="set">
      <div class="about">
        <div class="name" id="set-summaries">{words.show}</div>
        <div class="note">{summaries.ready ? words.note : words.notReady}</div>
      </div>
      <div class="options" role="group" aria-labelledby="set-summaries">
        <button aria-pressed={summaries.on} onclick={() => summarize(true)}>{words.on}</button>
        <button aria-pressed={!summaries.on} onclick={() => summarize(false)}>{words.off}</button>
      </div>
    </div>
  {/if}

  {#if translation}
    {@const words = strings.translation}
    <h2>{words.title}</h2>
    <div class="set">
      <div class="about">
        <label class="name" for="set-target">{words.target}</label>
        <div class="note">{words.targetNote}</div>
      </div>
      <select id="set-target" value={translation.target ?? ''} onchange={(e) => translate({ target: e.currentTarget.value || null })}>
        <option value="">{words.system(languageName(system))}</option>
        {#each TARGETS as code (code)}<option value={code}>{languageName(code)}</option>{/each}
      </select>
    </div>
    {#each Object.entries(translation.languages) as [language, choice] (language)}
      <div class="set">
        <div class="about">
          <div class="name">{languageName(language)}</div>
          <div class="note">{words.choice[choice]}</div>
        </div>
        <button class="plain" aria-label="{words.askAgain}: {languageName(language)}" onclick={() => askAgain(language)}>{words.askAgain}</button>
      </div>
    {/each}
  {/if}

  <h2>{strings.customise.title}</h2>
  <div class="set">
    <div class="about">
      <div class="name">{strings.customise.count($custom.commands.length)}</div>
      <div class="note">{strings.customise.note}</div>
    </div>
    <button class="plain" onclick={() => api.openLink(strings.customise.url)}>{strings.customise.help}</button>
    <button class="plain" onclick={() => api.showCustomFolder().catch((e) => (error = String(e)))}>{strings.customise.folder}</button>
  </div>
  {#each $custom.problems as problem}<p class="problem">{problem}</p>{/each}
</div>

<style>
  .settings {
    width: 100%;
    max-width: 680px;
    margin: 0 auto;
    padding: 20px 24px 40px;
  }
  h1 {
    margin: 0;
    font-size: 24px;
    letter-spacing: -0.015em;
  }
  h2 {
    margin: 30px 0 4px;
    font-size: 16px;
  }
  p {
    margin: 0;
  }
  .set {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 24px;
    padding: 14px 0;
    border-bottom: 1px solid var(--line);
  }
  .about {
    flex: 1 1 200px;
  }
  .name {
    font-weight: 600;
  }
  .note {
    color: var(--mute);
    font-size: 13px;
  }
  .warn {
    color: var(--warn);
  }
  .problem {
    margin-top: 10px;
    color: var(--warn);
    font-size: 13px;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  select,
  .plain {
    height: 32px;
    padding: 0 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--bg);
    color: var(--ink);
    font: inherit;
    font-size: 13px;
  }
  .plain:hover {
    background: var(--hover);
  }
  .options {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: 10px;
    background: var(--field);
    font-size: 13px;
  }
  .options button {
    height: 30px;
    padding: 0 13px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink2);
  }
  .options button[aria-pressed='true'] {
    background: var(--bg);
    color: var(--ink);
    font-weight: 600;
  }
</style>
