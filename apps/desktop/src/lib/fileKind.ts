export type FileKind = 'pdf' | 'image' | 'text' | 'sheet' | 'slides' | 'archive' | 'media' | 'other';

const KINDS: [FileKind, string][] = [
  ['pdf', 'pdf'],
  ['image', 'jpg jpeg png gif webp heic svg bmp tif tiff'],
  ['text', 'doc docx docm odt rtf txt md pages'],
  ['sheet', 'xls xlsx xlsm ods csv numbers'],
  ['slides', 'ppt pptx pptm odp key'],
  ['archive', 'zip rar 7z gz tar tgz dmg'],
  ['media', 'mp3 m4a wav mp4 mov avi mkv'],
];

/**
 * The last ending of a file name and its kind, for the label on the file. By
 * name and not by the type in the mail: the name decides what opens the file.
 */
export function fileKind(name: string): { label: string; kind: FileKind } {
  const ending = /[^.\s]\.([a-z0-9]{1,5})$/i.exec(name)?.[1]?.toLowerCase() ?? '';
  const kind = KINDS.find(([, endings]) => endings.split(' ').includes(ending))?.[0] ?? 'other';
  return { label: ending.toUpperCase() || 'FILE', kind };
}
