<script lang="ts">
  import { strings } from '../strings';
  import { lookForUpdate, newVersion, update, updating } from '../updates';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';
  import Switch from './Switch.svelte';

  let { settings, mac, change, run }: PageProps = $props();

  const text = strings.update;
  let looking = $state(false);
  let looked = $state(false);

  const look = () =>
    run(async () => {
      looking = true;
      looked = false;
      try {
        await lookForUpdate();
        looked = true;
      } finally {
        looking = false;
      }
    });
  const note = $derived(
    $updating ? text.busy($updating.percent) : $newVersion ? text.found($newVersion.version) : looked ? text.newest : undefined,
  );
</script>

{#if mac.updates}
  <h2>{text.title}</h2>
  <Row name={text.version(mac.version)} {note}>
    {#if $newVersion}
      {const found = $derived($newVersion)}
      <button class="plain" disabled={!!$updating} onclick={() => run(() => update(found))}>
        {found.installs ? text.install : text.download}
      </button>
    {:else}
      <button class="plain" disabled={looking} onclick={look}>{looking ? text.looking : text.look}</button>
    {/if}
  </Row>
  <Switch id="set-updates" name={text.daily} note={text.dailyNote} on={settings.lookForUpdates} onswitch={(lookForUpdates) => change({ lookForUpdates })} />
{/if}
