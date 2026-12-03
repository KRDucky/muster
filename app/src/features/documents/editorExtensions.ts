import StarterKit from '@tiptap/starter-kit';
import Link from '@tiptap/extension-link';
import Image from '@tiptap/extension-image';
import Youtube from '@tiptap/extension-youtube';
import { Table, TableRow, TableCell, TableHeader } from '@tiptap/extension-table';
import { Markdown } from '@tiptap/markdown';

/**
 * Tiptap 3 extension set for documents. Shared by the editor and the Markdown round-trip test.
 * Markdown in/out uses the official @tiptap/markdown package (not the third-party tiptap-markdown).
 * StarterKit 3 bundles Link; it is disabled there and configured here so doc: links stay in-app.
 */
export const documentExtensions = () => [
  StarterKit.configure({ link: false }),
  Link.configure({ openOnClick: false }),
  Image,
  Youtube.configure({ nocookie: true }),
  Table.configure({ resizable: true }),
  TableRow,
  TableHeader,
  TableCell,
  Markdown.configure({ markedOptions: { gfm: true } }),
];
