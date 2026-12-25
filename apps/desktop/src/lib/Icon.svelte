<script lang="ts" module>
  import { STAR } from './actionIcons';

  /** Line icons (24x24 view box, stroke only), drawn for this app. */
  const SHAPES = {
    reply: ['M9 14 4 9l5-5', 'M4 9h10a6 6 0 0 1 6 6v4'],
    reply_all: ['M7 14 2 9l5-5', 'M12 14 7 9l5-5', 'M7 9h9a6 6 0 0 1 6 6v4'],
    forward: ['m15 14 5-5-5-5', 'M20 9H10a6 6 0 0 0-6 6v4'],
    summary: ['M4 6h16M4 12h16M4 18h9'],
    text: ['M5 7V5h14v2', 'M12 5v14', 'M9 19h6'],
    image: ['M3 5h18v14H3z', 'm3 16 5-5 4 4 3-3 6 5', 'M15.5 9v.01'],
    language: ['M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z', 'M3 12h18', 'M12 3c5 5 5 13 0 18-5-5-5-13 0-18z'],
    open: ['M14 4h6v6', 'M20 4l-9 9', 'M18 14v6H4V6h6'],
    save: ['M12 4v11', 'm7 11 5 5 5-5', 'M5 20h14'],
    send: ['M4 11.5 20 4l-7 16-2.5-6.5z', 'M10.5 13.5 20 4'],
    attach: ['m20 11-8.5 8.5a5 5 0 0 1-7-7L13 4a3.4 3.4 0 0 1 4.8 4.8L9.5 17a1.7 1.7 0 0 1-2.4-2.4L15 7'],
    trash: ['M4 7h16', 'M9 7V4h6v3', 'M6 7l1 13h10l1-13'],
    star: [STAR],
    filter: ['M4 7h16', 'M7 12h10', 'M10 17h4'],
    close: ['M6 6l12 12', 'M18 6 6 18'],
    bold: ['M7 5h6a3.5 3.5 0 0 1 0 7H7z', 'M7 12h7a3.5 3.5 0 0 1 0 7H7z'],
    italic: ['M10 5h7', 'M7 19h7', 'm14 5-4 14'],
    bullets: ['M9 6h11M9 12h11M9 18h11', 'M4.5 6v.01M4.5 12v.01M4.5 18v.01'],
    numbers: ['M10 6h10M10 12h10M10 18h10', 'M4 4.5 5.5 4v5', 'M4 15h2.5L4 19h2.5'],
    link: ['M10 14a4 4 0 0 0 5.7 0l3.3-3.3a4 4 0 0 0-5.7-5.7L12 6.3', 'M14 10a4 4 0 0 0-5.7 0L5 13.3a4 4 0 0 0 5.7 5.7l1.3-1.3'],
    lock: ['M6 11h12v9H6z', 'M8.5 11V8a3.5 3.5 0 0 1 7 0v3'],
    seal: ['M12 3l7 3v5c0 5-3 8-7 10-4-2-7-5-7-10V6z', 'm9 11.5 2.2 2.2L15.5 9.5'],
    warning: ['M12 4 3 20h18z', 'M12 10v5', 'M12 17.5v.01'],
    quote: ['M4 5v14', 'M9 8h11M9 12h11M9 16h7'],
  };
  export type IconName = keyof typeof SHAPES;
</script>

<script lang="ts">
  let { name }: { name: IconName } = $props();
</script>

<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{#each SHAPES[name] as d}<path {d} />{/each}</svg>
