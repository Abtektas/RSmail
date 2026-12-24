<script lang="ts">
  import { acceptFrameMessage } from './frameMessages';

  let {
    msgid,
    plain,
    images,
    quotes = false,
    lang = null,
    onlink,
    onquotes = () => {},
    ontext = () => {},
  }: {
    msgid: string;
    plain: boolean;
    images: boolean;
    /** With `lang` only: the quoted history is translated and open. */
    quotes?: boolean;
    /** The language of a translation that is ready. */
    lang?: string | null;
    onlink: (url: string) => void;
    /** The reader opened the quoted history. */
    onquotes?: () => void;
    /** What the reader sees of the mail, not of a translation, and whether the mail holds text that is not seen. */
    ontext?: (text: string, hidden: boolean) => void;
  } = $props();

  let frame = $state<HTMLIFrameElement | null>(null);
  let height = $state(120);
  const translated = $derived(lang ? `&quotes=${quotes ? 1 : 0}&lang=${lang}` : '');
  const src = $derived(
    `mail://localhost/msg/${msgid}.html?plain=${plain ? 1 : 0}&images=${images ? 1 : 0}${translated}`,
  );

  function onmessage(ev: MessageEvent) {
    const m = acceptFrameMessage(ev, frame?.contentWindow);
    if (!m) return;
    if ('h' in m) height = Math.ceil(m.h);
    else if ('quotes' in m) onquotes();
    else if ('text' in m) ontext(m.text, m.hidden);
    else onlink(m.open);
  }
</script>

<svelte:window {onmessage} />

<!-- Mail is untrusted: scripts may run (only the pinned script of render/frame.js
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
