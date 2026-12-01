import type { MessageMarkup } from '@/types/models';
export declare function renderMessage(body: string, markup: MessageMarkup, opts: {
    meHandle: string;
    emotes: ReadonlySet<string>;
}): string;
export declare const mentionsMe: (body: string, meHandle: string) => boolean;
