import { Editor } from '@tiptap/core';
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

/** The compose editor: StarterKit (bold, italic, lists, quote, link). */
export function createEditor(
  el: HTMLElement,
  html: string,
  onChange: (html: string, text: string) => void,
): Editor {
  return new Editor({
    element: el,
    content: html,
    extensions: [
      StarterKit.configure({
        heading: false,
        codeBlock: false,
        link: { openOnClick: false, autolink: true, defaultProtocol: 'https' },
      }),
    ],
    editorProps: {
      transformPastedHTML: cleanPastedHtml,
      attributes: { class: 'editor-body', 'aria-label': 'Message' },
    },
    onUpdate: ({ editor }) => onChange(editor.getHTML(), editor.getText()),
  });
}
