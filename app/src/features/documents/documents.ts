import { originOf } from '@/services/http/scopedId';
import { useMyPermissions } from '@/hooks/queries';
import { can } from '@/lib/permissions';
import MarkdownIt from 'markdown-it';
import { useUi } from '@/stores/uiStore';

/** Document helpers shared by the editor, the tree, the side cards and blogs. */

/** Markdown to HTML for pages (raw HTML off: sanitize the output anyway). */
export const md = new MarkdownIt({ html: false, linkify: true });
export const selectDoc = (id: string, channelId: string | null = useUi.getState().selectedDocument?.channelId ?? null) => useUi.getState().set({ selectedDocument: { id, channelId } });
/** A `doc:<id>` link names a page by its id on its own server: the page it is on says which server. */
export const docLinkTarget = (id: string, fromDocId: string) => {
  const origin = originOf(fromDocId);
  return origin && !id.includes('|') ? `${origin}|${id}` : id;
};
/** A document title: 1–120 characters on one line (API.md "Documents"). */
export function titleProblem(title: string): string | null {
  if (!title.trim()) return 'A title is required';
  if (/[\r\n]/.test(title)) return 'One line only';
  if ([...title.trim()].length > 120) return 'At most 120 characters';
  return null;
}

/** Whether I may edit documents in a channel: `documents.edit` in its community (the server has the last word). */
export function useCanEditDocuments(communityId: string | null | undefined) {
  return can(useMyPermissions(communityId).data, 'documents.edit');
}
