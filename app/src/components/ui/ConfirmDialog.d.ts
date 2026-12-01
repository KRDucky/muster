import { type ReactNode } from 'react';
/** Explicit confirmation for destructive operations. `requireText` forces typing a name. */
export declare function ConfirmDialog({ trigger, title, body, confirmLabel, requireText, onConfirm, destructive }: {
    trigger: ReactNode;
    title: string;
    body: string;
    confirmLabel: string;
    requireText?: string;
    onConfirm: () => void | Promise<void>;
    destructive?: boolean;
}): import("react").JSX.Element;
