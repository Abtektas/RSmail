<script lang="ts" module>
  import type { Show } from './api';

  /** A translation the frame can load, and the version of the mail it is of. */
  export interface Shown {
    lang: string;
    subject: string;
    show: Show;
  }
</script>

<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { api, type Offer } from './api';
  import Icon from './Icon.svelte';
  import { languageName } from './languages';
  import { strings } from './strings';

  let {
    msgid,
    show,
    onshown,
  }: {
    msgid: string;
    show: Show;
    /** `null`: show the original. */
    onshown: (shown: Shown | null) => void;
  } = $props();

  const text = strings.translation;
  let offer = $state<Offer | null>(null);
  let wanted = $state(false);
  let status = $state<'busy' | 'done' | 'failed'>('busy');
  /** Number of the newest request; the answer of an older one counts for nothing. */
  let last = 0;
  /** The same for the offer: "Never" must not come back with an old one. */
  let lookup = 0;

  let bar = $state<HTMLElement>();

  // Each state has its own buttons: the focus goes from the old to the new ones.
  $effect.pre(() => {
    void [wanted, status, offer?.installed];
    if (!bar?.contains(document.activeElement)) return;
    void tick().then(() => {
      if (!bar?.contains(document.activeElement)) bar?.querySelector('button')?.focus();
    });
  });

  /** When the mail opens, and again while a language is missing. */
  async function look() {
    const mine = ++lookup;
    const found = await api.translationOffer(msgid).catch(() => null);
    if (mine !== lookup) return;
    offer = found;
    if (offer?.always && offer.installed) wanted = true;
  }

  onMount(() => {
    void look();
    return () => {
      last++;
      lookup++;
      if (wanted && status === 'busy') void api.stopTranslation(msgid).catch(() => {});
    };
  });

  // By value, so an equal `show` does not translate again.
  const version = $derived(JSON.stringify(show));
  $effect(() => {
    const asked = version;
    // Untracked: `msgid` counts as changed each time the thread is read again.
    if (wanted) untrack(() => void translate(JSON.parse(asked)));
  });

  async function translate(show: Show) {
    const mine = ++last;
    status = 'busy';
    const answer = await api.translate(msgid, show).catch(() => null);
    if (mine !== last) return;
    if (answer?.kind === 'done') {
      status = 'done';
      onshown({ lang: answer.target, subject: answer.subject, show });
    } else if (answer?.kind === 'notInstalled') {
      original();
      if (offer) offer.installed = false;
    } else {
      status = 'failed';
      onshown(null);
    }
  }

  function original() {
    last++;
    if (status === 'busy') void api.stopTranslation(msgid).catch(() => {});
    wanted = false;
    onshown(null);
  }

  async function choose(choice: 'always' | 'never') {
    if (!offer) return;
    const { source } = offer;
    lookup++;
    if (choice === 'always') wanted = true;
    else offer = null;
    const saved = await api.translationSettings();
    await api.setTranslationSettings({ ...saved, languages: { ...saved.languages, [source]: choice } });
  }
</script>

<!-- Back from System Settings, the language may be there. -->
<svelte:window onfocus={() => offer && !offer.installed && look()} />

{#if offer}
  {const language = $derived(languageName(offer.source))}
  <div class="notice" role="status" bind:this={bar}>
    <Icon name="language" />
    {#if !offer.installed}
      <span>{text.missing(language, languageName(offer.target))}</span>
      <button onclick={() => api.openLanguageSettings()}>{text.openSettings}</button>
      <button onclick={() => choose('never')}>{text.never}</button>
    {:else if !wanted}
      <span>{text.offer(language)}</span>
      <button onclick={() => (wanted = true)}>{text.translate(languageName(offer.target))}</button>
      <button onclick={() => choose('always')}>{text.always}</button>
      <button onclick={() => choose('never')}>{text.never}</button>
    {:else if status === 'busy'}
      <span>{text.busy}</span>
      <button onclick={original}>{strings.cancel}</button>
    {:else if status === 'done'}
      <span>{text.done(language)}</span>
      <button onclick={original}>{text.original}</button>
    {:else}
      <span>{text.failed}</span>
      <button onclick={() => translate(show)}>{strings.retry}</button>
    {/if}
  </div>
{/if}
