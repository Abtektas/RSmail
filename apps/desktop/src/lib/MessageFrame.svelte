<script lang="ts">
  import { acceptFrameMessage } from './frameMessages';

  let {
    msgid,
    plain,
    images,
    onlink,
  }: { msgid: string; plain: boolean; images: boolean; onlink: (url: string, text: string) => void } = $props();

  let frame = $state<HTMLIFrameElement | null>(null);
  let height = $state(120);
  const src = $derived(`mail://localhost/msg/${msgid}.html?plain=${plain ? 1 : 0}&images=${images ? 1 : 0}`);

  function onmessage(ev: MessageEvent) {
    const m = acceptFrameMessage(ev, frame?.contentWindow);
    if (!m) return;
    if ('h' in m) height = Math.ceil(m.h);
    else onlink(m.open, m.text);
  }
</script>

<svelte:window {onmessage} />

<!-- Mail is untrusted: scripts may run (only the pinned height/link script
     passes the CSP), but never with this app's origin. -->
<iframe bind:this={frame} {src} sandbox="allow-scripts" title="Message" style:height="{height}px"></iframe>

<style>
  iframe {
    display: block;
    width: 100%;
    border: 0;
    border-radius: 8px;
    background: transparent;
  }
</style>
