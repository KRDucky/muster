import { type JSX } from 'react';
import type { IDockviewPanelProps } from 'dockview';
import type { ModuleParams } from '@/types/workspace';
/** Rich text (Tiptap) ⇄ Markdown source ⇄ split live preview. BBCode can be imported. */
export declare function DocumentEditor({ docId }: {
    docId: string;
}): JSX.Element | null;
export declare function DocumentEditorPanel({ params }: IDockviewPanelProps<ModuleParams>): JSX.Element;
export declare function DocumentTreePanel(): JSX.Element;
/** Document channel = tree + editor in one panel, scoped to the channel's space. */
export declare function DocumentChannelView({ spaceId }: {
    spaceId: string;
}): JSX.Element;
export declare function DocumentOutlinePanel(): JSX.Element;
export declare function DocumentRevisionsPanel(): JSX.Element;
export declare function DocumentCommentsPanel(): JSX.Element;
export declare function DocumentRelatedPanel(): JSX.Element;
