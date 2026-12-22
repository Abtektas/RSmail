import { Editor } from '@tiptap/core';
import Image from '@tiptap/extension-image';
import StarterKit from '@tiptap/starter-kit';

/**
 * Pasted HTML without Office and web page styling: comments, `o:` tags,
 * `class`, `style` and `id` go; the structure stays.
 */
export function cleanPastedHtml(html: string): string {
  const doc = new DOMParser().parseFromString(`<body>${html}</body>`, 'text/html');
  const walk = (el: Element) => {
    for (const child of [...el.children]) {
      if (child.tagName.includes(':')) {
        child.remove();
        continue;
      }
      for (const attr of ['class', 'style', 'id', 'lang']) child.removeAttribute(attr);
      walk(child);
    }
  };
  const it = doc.createNodeIterator(doc.body, NodeFilter.SHOW_COMMENT);
  const comments: Node[] = [];
  for (let n = it.nextNode(); n; n = it.nextNode()) comments.push(n);
  comments.forEach((c) => c.parentNode?.removeChild(c));
  walk(doc.body);
  return doc.body.innerHTML;
}

/** How the editor deals with pictures. In the HTML they are always `cid:` links. */
export interface ImageHooks {
  /** Address the window can load for a Content-ID; `null` if this draft has no such picture. */
  url: (contentId: string) => string | null;
  /** Pictures were pasted. */
  paste: (files: File[]) => void;
}

const cidOf = (src: unknown) => (typeof src === 'string' && src.startsWith('cid:') ? src.slice(4) : null);

/** Pictures on the clipboard, if they are what was copied and not text that has some. */
function pastedImages(data: DataTransfer | null): File[] {
  const files = [...(data?.files ?? [])].filter((f) => f.type.startsWith('image/'));
  if (files.length === 0 || !data) return [];
  const html = new DOMParser().parseFromString(data.getData('text/html'), 'text/html');
  const text = data.getData('text/plain').trim() || html.body.textContent?.trim();
  return text ? [] : files;
}

/** Pasted pictures from web pages or other drafts have no file in this one. */
function dropForeignImages(html: string, images: ImageHooks): string {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const img of doc.querySelectorAll('img')) {
    const cid = cidOf(img.getAttribute('src'));
    if (cid === null || images.url(cid) === null) img.remove();
  }
  return doc.body.innerHTML;
}

/** The compose editor: StarterKit (bold, italic, lists, quote, link) and inline pictures. */
export function createEditor(
  el: HTMLElement,
  html: string,
  onChange: (html: string, text: string) => void,
  images: ImageHooks,
): Editor {
  return new Editor({
    element: el,
    content: html,
    extensions: [
      StarterKit.configure({
        heading: false,
        codeBlock: false,
        link: { openOnClick: false, autolink: true, defaultProtocol: 'https' },
        // It would change a draft that ends in a list by only opening it.
        trailingNode: false,
      }),
      Image.extend({
        parseHTML: () => [{ tag: 'img[src^="cid:"]' }],
        addNodeView: () => ({ node }) => {
          const dom = document.createElement('img');
          dom.alt = node.attrs.alt ?? '';
          for (const side of ['width', 'height']) {
            if (node.attrs[side]) dom.setAttribute(side, node.attrs[side]);
          }
          const url = images.url(cidOf(node.attrs.src) ?? '');
          if (url !== null) dom.src = url;
          return { dom };
        },
      }).configure({ inline: true }),
    ],
    editorProps: {
      transformPastedHTML: (html) => dropForeignImages(cleanPastedHtml(html), images),
      handlePaste: (_view, event) => {
        const files = pastedImages(event.clipboardData);
        if (files.length > 0) images.paste(files);
        return files.length > 0;
      },
      attributes: { class: 'editor-body', 'aria-label': 'Message' },
    },
    onUpdate: ({ editor }) => onChange(editor.getHTML(), editor.getText()),
  });
}
