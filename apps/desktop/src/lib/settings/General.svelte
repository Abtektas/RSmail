<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Appearance, type Permission } from '../api';
  import { strings } from '../strings';
  import Pick from './Pick.svelte';
  import Row from './Row.svelte';
  import type { PageProps } from './Settings.svelte';
  import Switch from './Switch.svelte';
  import Updates from './Updates.svelte';

  let { settings, mac, change, run }: PageProps = $props();

  const look = strings.look;
  const text = strings.prefs;
  let permission = $state<Permission | null>(null);

  const ask = () =>
    void api.notificationPermission().then(
      (p) => (permission = p),
      () => {},
    );
  onMount(ask);

  const options = <T extends string>(names: Record<T, string>) => Object.entries(names) as [T, string][];
  const paint = (part: Partial<Appearance>) => change({ appearance: { ...settings.appearance, ...part } });
</script>

<!-- Back from System Settings, the permission may have changed. -->
<svelte:window onfocus={ask} />

<Pick id="set-theme" name={look.theme} value={settings.appearance.theme} options={options(look.themes)} onpick={(theme) => paint({ theme })} />
<Pick id="set-density" name={look.density} value={settings.appearance.density} options={options(look.densities)} onpick={(density) => paint({ density })} />
<Pick id="set-width" name={look.mailWidth} value={settings.appearance.mailWidth} options={options(look.mailWidths)} onpick={(mailWidth) => paint({ mailWidth })} />
<Pick id="set-size" name={look.textSize} value={settings.appearance.textSize} options={options(look.textSizes)} onpick={(textSize) => paint({ textSize })} />
<Switch id="set-login" name={text.login} note={text.loginNote} on={mac.login} disabled={!mac.loginPossible} onswitch={(on) => run(() => api.setOpenAtLogin(on))} />

<h2>{text.notifications}</h2>
<Switch id="set-notify" name={text.notify} note={text.notifyNote} on={settings.notifications} onswitch={(notifications) => change({ notifications })} />
{#if permission === 'denied'}
  <Row name={text.blocked}>
    <button class="plain" onclick={() => run(api.openNotificationSettings)}>{text.systemSettings}</button>
  </Row>
{/if}
<Switch id="set-sender" name={text.sender} on={settings.showSenderAndSubject} disabled={!settings.notifications} onswitch={(showSenderAndSubject) => change({ showSenderAndSubject })} />
<Switch id="set-sound" name={text.sound} on={settings.notificationSound} disabled={!settings.notifications} onswitch={(notificationSound) => change({ notificationSound })} />

<Updates {settings} {mac} {change} {run} />
